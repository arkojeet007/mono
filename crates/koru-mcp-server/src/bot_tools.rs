// SPDX-License-Identifier: MPL-2.0

//! Transport-free port and canonical MCP declarations/schemas for Bot-domain
//! tools (`routines`, `memory`, `bots`).
//!
//! Policy and eligibility live in [`crate::registry`]. Application behavior
//! stays in `koru-bots-engine` and `koru-api-gateway-core`; neither this crate
//! nor `koru-bots-engine` depends on the other. Cross-crate contract tests in
//! `koru-api-gateway-core` pin the engine handler set and shared bounds against
//! these declarations.

use koru_ai_core::bots::{
    RESULT_CARD_ACTIONS_MAX, RESULT_CARD_BODY_MAX, RESULT_CARD_DOCUMENTS_MAX,
    RESULT_CARD_DRAFT_MAX, RESULT_CARD_LABEL_MAX, RESULT_CARD_TITLE_MAX,
};
use serde_json::{Value, json};

use crate::{
    RequestContext, ToolError, WorkspaceTool, published_schema,
    registry::{self, CallerKind},
};

/// Maximum items retained in one seen list (oldest drop past this cap).
pub const SEEN_LIST_CAP: usize = 2000;
/// Maximum distinct seen lists kept by one Bot.
pub const SEEN_LISTS_PER_BOT: usize = 32;
/// Maximum characters in a seen-list name.
pub const SEEN_NAME_MAX: usize = 64;
/// Maximum characters in one seen-list item.
pub const SEEN_ITEM_MAX: usize = 200;
/// Maximum items accepted in one `mark_seen` or `forget_seen` call.
pub const SEEN_ITEMS_PER_CALL: usize = 100;

/// Effort levels accepted by `create_routine` and `edit_routine`.
pub const EFFORT_LEVELS: &[&str] = &[
    "default", "off", "on", "minimal", "low", "medium", "high", "xhigh", "max",
];

/// Recurrence discriminator values accepted by `create_routine` and
/// `edit_routine`.
pub const RECURRENCE_TYPES: &[&str] = &["floating", "zoned"];

/// Terminal profile keys accepted by `open_terminal`.
pub const TERMINAL_PROGRAMS: &[&str] = &[
    "platform-shell",
    "powershell",
    "bash",
    "claude",
    "codex-cli",
    "opencode",
    "grok",
    "kimi",
    "copilot",
    "qwen",
    "antigravity",
    "muse",
    "devin",
];

/// The Bot-domain tools executed directly by `koru-bots-engine::own_tools`.
/// Excludes `create_bot` (gateway) and `read_bot_memory` (composite
/// engine + Store read routed through `bots_workspace` for Bots and the
/// gateway adapter for Persons), and gateway-backed `publish_artifact`.
pub const ENGINE_TOOLS: &[&str] = &[
    "list_routines",
    "create_routine",
    "edit_routine",
    "delete_routine",
    "run_routine",
    "set_routine_attention",
    "read_routine_result",
    "show_card",
    "clear_routine_reviews",
    "list_seen",
    "mark_seen",
    "forget_seen",
    "list_waiting_cards",
    "list_bots",
    "message_bot",
    "handoff_in_room",
    "suggest_participant",
    "list_conversations",
    "read_conversation",
    "read_older_messages",
    "open_terminal",
];

/// The engine routes the union. The pre-turn catalog only advertises
/// handlers available to this caller.
pub fn engine_tools_for(caller: CallerKind) -> impl Iterator<Item = &'static &'static str> {
    ENGINE_TOOLS
        .iter()
        .filter(move |name| registry::spec(name).is_some_and(|spec| spec.callers.allows(caller)))
}

/// The 8 Bot-domain tools exposed to an authenticated Person through the M3
/// supervised MCP worker.
pub const PERSON_BOT_TOOLS: &[&str] = &[
    "list_routines",
    "read_bot_memory",
    "list_seen",
    "list_bots",
    "create_bot",
    "message_bot",
    "list_conversations",
    "read_conversation",
];

/// Transport-free port for Bot-domain MCP tools.
///
/// Implementations live in the composition layer (gateway / supervised worker),
/// never in `koru-bots-engine` or `koru-mcp-server`.
pub trait BotTools: Send + Sync {
    fn invoke(
        &self,
        context: &RequestContext,
        tool: &str,
        arguments: Value,
    ) -> Result<Value, ToolError>;
}

/// All Bot-domain tool declarations projected for `caller` (caller-specific
/// required fields and compacted input schemas, without filtering by host
/// capability or toolset — callers filter through [`registry::is_eligible`]).
pub fn definitions(caller: CallerKind) -> Vec<WorkspaceTool> {
    let mut tools = Vec::with_capacity(24);

    let push = |tools: &mut Vec<WorkspaceTool>,
                name: &str,
                title: &str,
                description: &str,
                raw_schema: Value| {
        let spec = registry::spec(name).expect("bot_tools entry must exist in REGISTRY");
        if !spec.callers.allows(caller) {
            return;
        }
        let input_schema = Value::Object(published_schema::compact_input_schema(
            raw_schema.as_object().expect("tool input schema object"),
        ));
        tools.push(WorkspaceTool {
            name: name.to_owned(),
            title: title.to_owned(),
            description: description.to_owned(),
            input_schema,
            output_schema: Value::Null,
            safety: spec.safety,
        });
    };

    let recurrence_schema = || {
        json!({
            "oneOf": [
                {
                    "type": "object",
                    "properties": {
                        "type": {"const": "floating"},
                        "cron": {"type": "string"}
                    },
                    "required": ["type", "cron"],
                    "additionalProperties": false
                },
                {
                    "type": "object",
                    "properties": {
                        "type": {"const": "zoned"},
                        "cron": {"type": "string"},
                        "zone": {"type": "string"}
                    },
                    "required": ["type", "cron", "zone"],
                    "additionalProperties": false
                }
            ]
        })
    };

    let seen_list_schema = || {
        json!({
            "type": "string",
            "minLength": 1,
            "maxLength": SEEN_NAME_MAX
        })
    };

    let seen_items_schema = || {
        json!({
            "type": "array",
            "minItems": 1,
            "maxItems": SEEN_ITEMS_PER_CALL,
            "items": {
                "type": "string",
                "minLength": 1,
                "maxLength": SEEN_ITEM_MAX
            }
        })
    };

    // ── routines ────────────────────────────────────────────────────────────
    push(
        &mut tools,
        "list_routines",
        "List routines",
        match caller {
            CallerKind::Person => {
                "List an owned Bot's Routines with revisions, timing, on/off state, objective and model/effort. Pass next as after for another page."
            }
            CallerKind::GlobalBot => {
                "List your Routines or pass bot_id for a Bot in this profile when the task allows it. Pass next as after."
            }
            CallerKind::Bot => {
                "List your Routines with exact revisions, timing, state, and model/effort (absent: agent default). Optional bot_id must equal yourself. Pass next as after for another page."
            }
        },
        bot_scoped_schema(
            caller,
            vec![(
                "after",
                json!({"type": ["string", "null"], "format": "uuid"}),
            )],
            &[],
        ),
    );

    push(
        &mut tools,
        "create_routine",
        "Create routine",
        "Create an enabled Routine for yourself with narrow access. Get expected_bot_revision from list_routines. Omitted model/effort use the agent default. Write objective in clean Markdown (short headings, bullet lists, blank lines — never one wall of text); the person reads and amends it in Edit routine. Explain task and timing to the person. Reuse id and identical arguments after uncertainty; do not broaden access or restart a paused Routine. Five-field cron forms, zones and invalid_schedule rules: get_documentation section native-bot-tools.",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "expected_bot_revision": {"type": "integer", "minimum": 1},
                "name": {"type": "string"},
                "objective": {"type": "string"},
                "recurrence": recurrence_schema(),
                "model": {"type": "string"},
                "effort": {"type": "string", "enum": EFFORT_LEVELS}
            },
            "required": ["id", "expected_bot_revision", "name", "objective", "recurrence"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "edit_routine",
        "Edit routine",
        "Update your Routine's name, objective, timing, and optional model/effort at its exact revision from list_routines; on/off state and access stay unchanged. Write objective in clean Markdown (short headings, bullet lists, blank lines — never one wall of text); the person reads and amends it in Edit routine. Reuse id and identical arguments after uncertainty. Five-field cron forms and invalid_schedule rules: get_documentation section native-bot-tools.",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "routine": {"type": "string", "format": "uuid"},
                "revision": {"type": "integer", "minimum": 1},
                "name": {"type": "string"},
                "objective": {"type": "string"},
                "recurrence": recurrence_schema(),
                "model": {"type": "string"},
                "effort": {"type": "string", "enum": EFFORT_LEVELS}
            },
            "required": ["id", "routine", "revision", "name", "objective", "recurrence"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "delete_routine",
        "Delete routine",
        "Permanently delete your Routine at its exact revision from list_routines (confirm first unless named). Running work and past results stay. Reuse id and identical arguments after uncertainty.",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "routine": {"type": "string", "format": "uuid"},
                "revision": {"type": "integer", "minimum": 1}
            },
            "required": ["id", "routine", "revision"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "run_routine",
        "Run routine",
        "Request one run of your Routine at its exact revision from list_routines without changing on/off state or access. Returns a durable queued or skipped occurrence receipt, not a completed result: acknowledge state and finish this turn without polling. Reuse id and identical arguments after uncertainty.",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "routine": {"type": "string", "format": "uuid"},
                "revision": {"type": "integer", "minimum": 1}
            },
            "required": ["id", "routine", "revision"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "set_routine_attention",
        "Set routine attention",
        "Declare before finishing a Routine run whether the person needs to review or act on it, using occurrence from the delivered Routine message. Set needs_person=false when purely informational or unchanged (no card shown); omission shows a card conservatively. Still finish with your result text. Reuse id and identical arguments after uncertainty.",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "occurrence": {"type": "string", "format": "uuid"},
                "needs_person": {"type": "boolean"}
            },
            "required": ["id", "occurrence", "needs_person"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "read_routine_result",
        "Read routine result",
        "Read the full retained Routine result attached to a person's message using routine_context.occurrence; pass next as offset until complete.",
        json!({
            "type": "object",
            "properties": {
                "occurrence": {"type": "string", "format": "uuid"},
                "offset": {"type": "integer", "minimum": 0}
            },
            "required": ["occurrence"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "clear_routine_reviews",
        "Clear routine reviews",
        "Mark your pending Routine review cards read/cleared — all Routines when routine is omitted, or one Routine by UUID from list_routines. Open questions stay. Reuse id and identical arguments after uncertainty.",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "routine": {"type": ["string", "null"], "format": "uuid"}
            },
            "required": ["id"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "show_card",
        "Show card",
        "Show this Routine result as a review card. Use occurrence from the delivered Routine message and call before finishing; still finish with result text. A card always needs the person. Actions are answers (up to 3, at most one primary; Not now is automatic): do no proposed work until pressed. Follow schema bounds (invalid_card if exceeded). Reuse id and identical arguments after uncertainty.",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "occurrence": {"type": "string", "format": "uuid"},
                "card": {
                    "type": "object",
                    "properties": {
                        "title": {"type": "string", "minLength": 1, "maxLength": RESULT_CARD_TITLE_MAX},
                        "body": {"type": "string", "maxLength": RESULT_CARD_BODY_MAX},
                        "documents": {
                            "type": "array",
                            "maxItems": RESULT_CARD_DOCUMENTS_MAX,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "document": {"type": "string", "format": "uuid"},
                                    "label": {"type": "string", "minLength": 1, "maxLength": RESULT_CARD_LABEL_MAX},
                                    "detail": {"type": "string", "minLength": 1, "maxLength": RESULT_CARD_LABEL_MAX}
                                },
                                "required": ["document", "label"],
                                "additionalProperties": false
                            }
                        },
                        "draft": {
                            "type": "object",
                            "properties": {
                                "text": {"type": "string", "minLength": 1, "maxLength": RESULT_CARD_DRAFT_MAX},
                                "editable": {"type": "boolean"}
                            },
                            "required": ["text"],
                            "additionalProperties": false
                        },
                        "actions": {
                            "type": "array",
                            "maxItems": RESULT_CARD_ACTIONS_MAX,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "id": {"type": "string", "minLength": 1, "maxLength": RESULT_CARD_LABEL_MAX},
                                    "label": {"type": "string", "minLength": 1, "maxLength": RESULT_CARD_LABEL_MAX},
                                    "primary": {"type": "boolean"}
                                },
                                "required": ["id", "label"],
                                "additionalProperties": false
                            }
                        }
                    },
                    "required": ["title"],
                    "additionalProperties": false
                }
            },
            "required": ["id", "occurrence", "card"],
            "additionalProperties": false
        }),
    );

    // ── memory ──────────────────────────────────────────────────────────────
    push(
        &mut tools,
        "read_bot_memory",
        "Read bot memory",
        match caller {
            CallerKind::Person => {
                "Read an owned Bot's bound Memory page (null if unbound) and seen-list summaries. Missing or trashed bound pages refuse explicitly."
            }
            CallerKind::GlobalBot => {
                "Read your Memory page and seen-list summaries. For another Bot in this profile pass bot_id. Requires profile reach."
            }
            CallerKind::Bot => {
                "Read your bound Memory page (null if unbound) and seen-list summaries. Optional bot_id must equal yourself."
            }
        },
        bot_scoped_schema(caller, vec![], &[]),
    );

    push(
        &mut tools,
        "list_seen",
        "List seen",
        match caller {
            CallerKind::Person => {
                "Without list: an owned Bot's seen-list summaries. With list: items in lexicographic order (optional prefix); pass next as after."
            }
            CallerKind::GlobalBot => {
                "Without list, read seen-list summaries. With list, read items by prefix. Pass next as after. Optional bot_id in this profile requires profile reach for other Bots."
            }
            CallerKind::Bot => {
                "Without list: your seen-list summaries. With list: items in order (optional prefix); pass next as after. Optional bot_id must equal yourself."
            }
        },
        bot_scoped_schema(
            caller,
            vec![
                ("list", seen_list_schema()),
                (
                    "prefix",
                    json!({"type": "string", "maxLength": SEEN_ITEM_MAX}),
                ),
                ("after", json!({"type": "string"})),
            ],
            &[],
        ),
    );

    push(
        &mut tools,
        "mark_seen",
        "Mark seen",
        &format!(
            "Record items in a named seen list (shared across your Routines) and return only items not already present, preventing duplicate reports. Max {SEEN_ITEMS_PER_CALL} items of {SEEN_ITEM_MAX} chars per call; lists keep newest {SEEN_LIST_CAP} ({SEEN_LISTS_PER_BOT} lists max). Not for facts (use Memory). Reuse id and identical arguments after uncertainty."
        ),
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "list": seen_list_schema(),
                "items": seen_items_schema()
            },
            "required": ["id", "list", "items"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "forget_seen",
        "Forget seen",
        "Remove items from one of your seen lists, so they count as new again. Reuse id and identical arguments after uncertainty.",
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "format": "uuid"},
                "list": seen_list_schema(),
                "items": seen_items_schema()
            },
            "required": ["id", "list", "items"],
            "additionalProperties": false
        }),
    );

    // ── bots ────────────────────────────────────────────────────────────────
    push(
        &mut tools,
        "list_waiting_cards",
        "List waiting cards",
        "Read what needs the person's attention across this profile. One entry per pending card in queue order. Pass next as cursor. Cannot answer or clear a card. Requires a profile-wide task.",
        json!({
            "type":"object",
            "properties":{"cursor":{"type":"string","maxLength":2048}},
            "additionalProperties":false
        }),
    );
    push(
        &mut tools,
        "list_bots",
        "List bots",
        match caller {
            CallerKind::Person => {
                "List active Bots in a workspace (including paused ones), paged by Bot ID. Pass next as after for another page."
            }
            CallerKind::GlobalBot => {
                "List other active Bots in reach, optionally filtered by home workspace_id. Pass next as after. Only room_member=true can receive a handoff."
            }
            CallerKind::Bot => {
                "List other active Bots in your home workspace. Only room_member=true IDs can receive handoff_in_room in this Room. Pass next as after for another page."
            }
        },
        match caller {
            CallerKind::Person => json!({
                "type": "object",
                "properties": {
                    "workspace_id": {"type": "string", "format": "uuid"},
                    "after": {"type": ["string", "null"], "format": "uuid"}
                },
                "required": ["workspace_id"],
                "additionalProperties": false
            }),
            CallerKind::Bot | CallerKind::GlobalBot => json!({
                "type": "object",
                "properties": {
                    "workspace_id": {"type": ["string", "null"], "format": "uuid"},
                    "after": {"type": ["string", "null"], "format": "uuid"}
                },
                "additionalProperties": false
            }),
        },
    );

    push(
        &mut tools,
        "create_bot",
        "Create bot",
        "Create a Bot in a workspace with the default agent, managed folder, Default access and optional Role Markdown (also sent to start its main chat). Reuse idempotency_key and intent to retry safely.",
        json!({
            "type": "object",
            "properties": {
                "workspace_id": {"type": "string", "format": "uuid"},
                "name": {"type": "string"},
                "role": {"type": "string"},
                "idempotency_key": {"type": "string", "format": "uuid"}
            },
            "required": ["workspace_id", "name", "idempotency_key"],
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "message_bot",
        "Message bot",
        match caller {
            CallerKind::Person => {
                "Send a durable message to an owned Bot without waiting. Omit thread for its main conversation. Read replies with read_conversation. Reuse id and identical arguments after uncertainty."
            }
            CallerKind::Bot | CallerKind::GlobalBot => {
                "Outside assignments and Rooms, send another Bot a message. Omit thread to open a side thread whose answer continues your conversation. source_message must name work offered to this turn. Never claim a reply from acceptance alone. Reuse id and identical arguments after uncertainty."
            }
        },
        match caller {
            CallerKind::Person => json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "format": "uuid"},
                    "to": {"type": "string", "format": "uuid"},
                    "body": {"type": "string"},
                    "thread": {"type": ["string", "null"], "format": "uuid"},
                    "deadline_ms": {"type": ["integer", "null"]}
                },
                "required": ["id", "to", "body"],
                "additionalProperties": false
            }),
            CallerKind::Bot | CallerKind::GlobalBot => json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string", "format": "uuid"},
                    "to": {"type": "string", "format": "uuid"},
                    "source_message": {"type": "string", "format": "uuid"},
                    "body": {"type": "string"},
                    "thread": {"type": ["string", "null"], "format": "uuid"},
                    "deadline_ms": {"type": ["integer", "null"]}
                },
                "required": ["id", "to", "source_message", "body"],
                "additionalProperties": false
            }),
        },
    );

    push(
        &mut tools,
        "handoff_in_room",
        "Hand off in Room",
        "Queue work for another current Room member. Reuse request_id for retries. Prose alone never hands off.",
        json!({
            "type":"object", "properties":{
                "request_id":{"type":"string","format":"uuid"},
                "to":{"type":"string","format":"uuid"},
                "body":{"type":"string","minLength":1},
                "follow_up":{"type":"string","minLength":1,"description":"Optional task for the asking Bot to complete in this Room when the recipient answers."}
            }, "required":["request_id","to","body"], "additionalProperties":false
        }),
    );
    push(
        &mut tools,
        "suggest_participant",
        "Suggest a participant",
        "Ask the person to add a Bot. Grants no access. Reuse request_id for retries.",
        json!({
            "type":"object","properties":{
                "request_id":{"type":"string","format":"uuid"},
                "to":{"type":"string","format":"uuid"}
            }, "required":["request_id","to"], "additionalProperties":false
        }),
    );

    let conversation_cursor_union = json!({
        "oneOf": [
            {
                "type": "object",
                "properties": {
                    "at_ms": {"type": "integer"},
                    "id": {"type": "string", "format": "uuid"}
                },
                "required": ["at_ms", "id"],
                "additionalProperties": false
            },
            {
                "type": "object",
                "properties": {
                    "main": {"type": "boolean"},
                    "updated_at_ms": {"type": "integer"},
                    "thread": {"type": "string", "format": "uuid"}
                },
                "required": ["main", "updated_at_ms", "thread"],
                "additionalProperties": false
            },
            {
                "type": "null"
            }
        ]
    });

    push(
        &mut tools,
        "list_conversations",
        "List conversations",
        match caller {
            CallerKind::Person => {
                "List an owned Bot's conversations, main first then newest activity. Pass next as before ({main, updated_at_ms, thread}) for an older page."
            }
            CallerKind::GlobalBot => {
                "List active conversations by latest activity. Pass next as before. Optional bot_id in this profile requires profile reach for other Bots."
            }
            CallerKind::Bot => {
                "List your other active conversations, newest activity first, with kind, title, participants, Routine, and message count. Optional bot_id must equal yourself. Pass next as before ({at_ms, id}) for an older page."
            }
        },
        bot_scoped_schema(caller, vec![("before", conversation_cursor_union)], &[]),
    );

    push(
        &mut tools,
        "read_conversation",
        "Read conversation",
        match caller {
            CallerKind::Person => {
                "Read an ordered page of messages in a conversation an owned Bot participates in. Pass next as after for the next page."
            }
            CallerKind::GlobalBot => {
                "Read messages in a conversation of yours or, with profile reach, of another Bot named by bot_id. Pass next as after."
            }
            CallerKind::Bot => {
                "Read an ordered page of messages in a conversation you take part in. Optional bot_id must equal yourself. Pass next as after for the next page."
            }
        },
        bot_scoped_schema(
            caller,
            vec![
                ("conversation", json!({"type": "string", "format": "uuid"})),
                ("after", json!({"type": "integer", "minimum": 0})),
            ],
            &["conversation"],
        ),
    );

    push(
        &mut tools,
        "read_older_messages",
        "Read older messages",
        "Read an ordered page of messages in this conversation. Use the last sequence as after to read the next page.",
        json!({
            "type": "object",
            "properties": {
                "after": {"type": "integer", "minimum": 0}
            },
            "additionalProperties": false
        }),
    );

    push(
        &mut tools,
        "publish_artifact",
        "Publish artifact",
        "Publish a small generated file or picture to this thread. Send standard base64 in bytes, never a path. Keep the complete tool call under 1 MiB. Reuse the request_id only to retry the identical file.",
        json!({
            "type":"object","additionalProperties":false,
            "required":["request_id","file_name","mime_type","bytes"],
            "properties":{
                "request_id":{"type":"string","format":"uuid"},
                "file_name":{"type":"string","description":"File name with extension, e.g. report.csv"},
                "mime_type":{"type":"string","description":"Must match the content and extension, e.g. text/csv"},
                "bytes":{"type":"string","contentEncoding":"base64"}
            }
        }),
    );

    push(
        &mut tools,
        "open_terminal",
        "Open terminal",
        "Open a terminal tab (shell or agent CLI) in an absolute folder on this computer in the person's Koru window. You cannot type into it; tell them what to run. Opens automatically only in conversations the person is in; elsewhere returns a koru-terminal: link to write for them to click. Omit program for the usual shell.",
        json!({
            "type": "object",
            "properties": {
                "directory": {"type": "string"},
                "program": {"type": "string", "enum": TERMINAL_PROGRAMS}
            },
            "required": ["directory"],
            "additionalProperties": false
        }),
    );

    tools
}

/// Convert Bot-domain declarations into published `rmcp::model::Tool` values
/// with full safety annotations (`readOnlyHint`, `destructiveHint`,
/// `idempotentHint`, `openWorldHint`) matching [`crate::registry::REGISTRY`].
pub fn rmcp_tools(caller: CallerKind) -> Vec<rmcp::model::Tool> {
    definitions(caller)
        .into_iter()
        .map(|tool| {
            let schema = tool.input_schema.as_object().cloned().unwrap_or_default();
            let annotations = rmcp::model::ToolAnnotations::new()
                .read_only(tool.safety.read_only)
                .destructive(tool.safety.destructive)
                .idempotent(tool.safety.idempotent)
                .open_world(tool.safety.open_world);
            rmcp::model::Tool::new(tool.name, tool.description, std::sync::Arc::new(schema))
                .with_title(tool.title)
                .with_annotations(annotations)
        })
        .collect()
}

/// Build an object schema where `bot_id` is required for `Person` and optional
/// (nullable) self-selector for `Bot`.
fn bot_scoped_schema(
    caller: CallerKind,
    extra_properties: Vec<(&str, Value)>,
    extra_required: &[&str],
) -> Value {
    let mut properties = serde_json::Map::new();
    let mut required: Vec<Value> = Vec::new();
    match caller {
        CallerKind::Person => {
            properties.insert("bot_id".into(), json!({"type": "string", "format": "uuid"}));
            required.push(Value::String("bot_id".into()));
        }
        CallerKind::Bot | CallerKind::GlobalBot => {
            properties.insert(
                "bot_id".into(),
                json!({"type": ["string", "null"], "format": "uuid"}),
            );
        }
    }
    for (name, schema) in extra_properties {
        properties.insert(name.into(), schema);
    }
    for name in extra_required {
        required.push(Value::String((*name).into()));
    }
    let mut schema = serde_json::Map::new();
    schema.insert("type".into(), Value::String("object".into()));
    schema.insert("properties".into(), Value::Object(properties));
    if !required.is_empty() {
        schema.insert("required".into(), Value::Array(required));
    }
    schema.insert("additionalProperties".into(), Value::Bool(false));
    Value::Object(schema)
}

#[cfg(test)]
mod tests;
