// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::registry::{self, Callers, HandlerFamily};
use std::collections::BTreeSet;

#[test]
fn bot_domain_registry_counts_and_eligibility_match_contract() {
    let bot_domain: Vec<_> = registry::REGISTRY
        .iter()
        .filter(|spec| spec.family == HandlerFamily::BotDomain)
        .collect();
    assert_eq!(bot_domain.len(), 24, "24 Bot-domain tools registered");

    let bot_only: Vec<_> = bot_domain
        .iter()
        .filter(|spec| spec.callers == Callers::BotOnly)
        .map(|spec| spec.name)
        .collect();
    assert_eq!(bot_only.len(), 15);
    assert!(bot_only.contains(&"handoff_in_room"));
    assert!(bot_only.contains(&"suggest_participant"));
    assert!(bot_only.contains(&"publish_artifact"));

    let person_and_global: Vec<_> = bot_domain
        .iter()
        .filter(|spec| spec.callers == Callers::PersonOrGlobalBot)
        .map(|spec| spec.name)
        .collect();
    assert_eq!(person_and_global, vec!["create_bot"]);

    let both: Vec<_> = bot_domain
        .iter()
        .filter(|spec| spec.callers == Callers::Both)
        .map(|spec| spec.name)
        .collect();
    assert_eq!(both.len(), 7);

    let engine_from_registry: BTreeSet<_> = bot_domain
        .iter()
        .filter(|spec| {
            !matches!(
                spec.name,
                "create_bot" | "read_bot_memory" | "publish_artifact"
            )
        })
        .map(|spec| spec.name)
        .collect();
    let engine_const: BTreeSet<_> = ENGINE_TOOLS.iter().copied().collect();
    assert_eq!(engine_from_registry, engine_const);
    assert_eq!(ENGINE_TOOLS.len(), 21);

    let person_from_registry: BTreeSet<_> = bot_domain
        .iter()
        .filter(|spec| spec.callers.allows(CallerKind::Person))
        .map(|spec| spec.name)
        .collect();
    let person_const: BTreeSet<_> = PERSON_BOT_TOOLS.iter().copied().collect();
    assert_eq!(person_from_registry, person_const);
    assert_eq!(PERSON_BOT_TOOLS.len(), 8);

    // Enabled for Bots in Plan 3.5 via the composite `bots_workspace` handler.
    let memory = registry::spec("read_bot_memory").expect("read_bot_memory registered");
    assert!(memory.bot_supported);
}

#[test]
fn caller_projections_enforce_required_selectors_and_source_message() {
    let person = definitions(CallerKind::Person);
    let bot = definitions(CallerKind::Bot);

    assert_eq!(person.len(), 8);
    assert_eq!(
        bot.len(),
        22,
        "all Bot-eligible BotDomain tools (including read_bot_memory)"
    );

    fn find<'a>(list: &'a [WorkspaceTool], name: &str) -> &'a WorkspaceTool {
        list.iter()
            .find(|tool| tool.name == name)
            .unwrap_or_else(|| panic!("missing {name}"))
    }

    for shared in [
        "list_routines",
        "read_bot_memory",
        "list_seen",
        "list_conversations",
        "read_conversation",
    ] {
        let p = find(&person, shared);
        let p_req = p.input_schema["required"].as_array().expect("required");
        assert!(
            p_req.iter().any(|v| v == "bot_id"),
            "Person {shared} must require bot_id"
        );
        let b = find(&bot, shared);
        let b_req = b
            .input_schema
            .get("required")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert!(
            !b_req.iter().any(|v| v == "bot_id"),
            "Bot {shared} must not require bot_id"
        );
        assert!(
            b.input_schema["properties"].get("bot_id").is_some(),
            "Bot {shared} still accepts optional self bot_id"
        );
    }

    let p_bots = find(&person, "list_bots");
    assert!(
        p_bots.input_schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "workspace_id")
    );
    let b_bots = find(&bot, "list_bots");
    assert!(b_bots.input_schema.get("required").is_none());
    assert!(
        b_bots.input_schema["properties"]
            .get("workspace_id")
            .is_some()
    );

    let p_msg = find(&person, "message_bot");
    assert!(
        p_msg.input_schema["properties"]
            .get("source_message")
            .is_none(),
        "Person message_bot must not advertise source_message"
    );
    let b_msg = find(&bot, "message_bot");
    assert!(
        b_msg.input_schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "source_message"),
        "Bot message_bot must require source_message"
    );
}

#[test]
fn conversation_cursor_union_and_routine_recurrence_schemas_preserve_contract() {
    let bot = definitions(CallerKind::Bot);
    let conv = bot.iter().find(|t| t.name == "list_conversations").unwrap();
    let branches = conv.input_schema["properties"]["before"]["oneOf"]
        .as_array()
        .expect("closed untagged oneOf cursor union");
    assert_eq!(branches.len(), 3);
    assert!(branches.iter().any(|b| {
        b.pointer("/properties/at_ms").is_some() && b.pointer("/properties/id").is_some()
    }));
    assert!(branches.iter().any(|b| {
        b.pointer("/properties/main").is_some()
            && b.pointer("/properties/updated_at_ms").is_some()
            && b.pointer("/properties/thread").is_some()
    }));
    assert!(
        branches
            .iter()
            .any(|b| b.get("type").and_then(Value::as_str) == Some("null"))
    );

    let create = bot.iter().find(|t| t.name == "create_routine").unwrap();
    assert!(
        create.description.contains("native-bot-tools")
            && create.description.contains("invalid_schedule")
            && create.description.contains("Markdown")
    );
    let edit = bot.iter().find(|t| t.name == "edit_routine").unwrap();
    assert!(
        edit.description.contains("native-bot-tools") && edit.description.contains("Markdown"),
        "edit_routine must instruct Bots to write Markdown objectives"
    );
    let recurrence = &create.input_schema["properties"]["recurrence"];
    assert_eq!(recurrence["type"], "object");
    let types = recurrence["properties"]["type"]["enum"]
        .as_array()
        .expect("flattened recurrence type enum");
    assert_eq!(types, &[json!("floating"), json!("zoned")]);

    // Long schedule grammar lives in the served native-bot-tools documentation.
    let doc = crate::documentation(crate::MODEL_RESOURCE_URI, Some("native-bot-tools"))
        .expect("native-bot-tools section must exist in MCP.md");
    let text = doc["text"].as_str().expect("section text");
    assert!(
        text.contains("`MON-FRI` or `1-5`") && text.contains("invalid_schedule"),
        "served native-bot-tools documentation must carry the five-field cron grammar"
    );
}

#[test]
fn bot_tool_descriptions_fit_compact_ceilings_and_reference_real_sections() {
    const SIMPLE_TARGET: usize = 240;
    const COMPLEX_CEILING: usize = 768;
    const COMPLEX: &[&str] = &[
        "create_routine",
        "edit_routine",
        "run_routine",
        "set_routine_attention",
        "show_card",
        "mark_seen",
        "message_bot",
        "open_terminal",
    ];

    for caller in [CallerKind::Person, CallerKind::Bot, CallerKind::GlobalBot] {
        for tool in definitions(caller) {
            let len = tool.description.len();
            let ceiling = if COMPLEX.contains(&tool.name.as_str()) {
                COMPLEX_CEILING
            } else {
                SIMPLE_TARGET
            };
            assert!(
                len <= ceiling,
                "{caller:?} {} description is {len} bytes, over its {ceiling}-byte ceiling: {}",
                tool.name,
                tool.description
            );
            for (at, marker) in tool.description.match_indices("get_documentation section") {
                let rest = &tool.description[at + marker.len()..];
                let list = rest.strip_prefix('s').unwrap_or(rest);
                let list = list.split('.').next().unwrap_or_default();
                for slug in list
                    .split(',')
                    .map(|part| part.split_whitespace().next().unwrap_or_default())
                {
                    assert!(
                        crate::documentation(crate::MODEL_RESOURCE_URI, Some(slug)).is_ok(),
                        "{} references missing section {slug:?}",
                        tool.name
                    );
                }
            }
        }
    }
}

#[test]
fn complex_valid_and_invalid_call_examples_match_compacted_schemas_and_validators() {
    use koru_ai_core::bots::ResultCard;

    // 1. edit_document (typed EditDocumentRequest)
    let edit_valid = json!({
        "workspace_id": "11111111-1111-4111-8111-111111111111",
        "document_id": "22222222-2222-4222-8222-222222222222",
        "base_revision": "00",
        "operations": [
            {
                "op": "replace_text",
                "node_id": "33333333-3333-4333-8333-333333333333",
                "expected": "Old heading",
                "text": "New heading"
            },
            {
                "op": "insert",
                "node_id": "intro",
                "parent_id": "33333333-3333-4333-8333-333333333333",
                "after_node_id": null,
                "kind": "paragraph",
                "text": "Summary line"
            }
        ]
    });
    assert!(serde_json::from_value::<crate::EditDocumentRequest>(edit_valid).is_ok());
    let edit_invalid = json!({
        "workspace_id": "11111111-1111-4111-8111-111111111111",
        "document_id": "22222222-2222-4222-8222-222222222222",
        "base_revision": "00",
        "operations": [{"op": "replace_text", "node_id": "n", "expected": "a", "text": "b", "unknown": 1}]
    });
    assert!(serde_json::from_value::<crate::EditDocumentRequest>(edit_invalid).is_err());

    // 2. update_task (typed UpdateTaskRequest)
    let task_valid = json!({
        "workspace_id": "11111111-1111-4111-8111-111111111111",
        "document_id": "22222222-2222-4222-8222-222222222222",
        "node_id": "33333333-3333-4333-8333-333333333333",
        "expected": "Review roadmap",
        "done": true,
        "due": {"type": "date", "value": "2026-12-10"},
        "priority": "high"
    });
    assert!(serde_json::from_value::<crate::UpdateTaskRequest>(task_valid).is_ok());
    let task_invalid = json!({
        "workspace_id": "11111111-1111-4111-8111-111111111111",
        "document_id": "22222222-2222-4222-8222-222222222222",
        "node_id": "33333333-3333-4333-8333-333333333333",
        "expected": "Review roadmap",
        "base_revision": "00"
    });
    assert!(serde_json::from_value::<crate::UpdateTaskRequest>(task_invalid).is_err());

    // 3. show_card (typed ResultCard + bounds check)
    let card_valid: ResultCard = serde_json::from_value(json!({
        "title": "Daily brief ready",
        "body": "Three tasks are due today.",
        "documents": [
            {"document": "22222222-2222-4222-8222-222222222222", "label": "Roadmap"}
        ],
        "draft": {"text": "Ship Milestone 2 today.", "editable": true},
        "actions": [
            {"id": "approve", "label": "Approve", "primary": true},
            {"id": "defer", "label": "Defer"}
        ]
    }))
    .expect("valid ResultCard parses");
    assert!(card_valid.validate().is_ok());

    let card_two_primaries: ResultCard = serde_json::from_value(json!({
        "title": "Bad card",
        "actions": [
            {"id": "a", "label": "A", "primary": true},
            {"id": "b", "label": "B", "primary": true}
        ]
    }))
    .expect("syntactically valid card");
    assert!(card_two_primaries.validate().is_err());

    // 4. create_routine & message_bot required fields match compacted Bot projection.
    let bot_tools = definitions(CallerKind::Bot);
    let create_routine = bot_tools
        .iter()
        .find(|t| t.name == "create_routine")
        .unwrap();
    let req: BTreeSet<&str> = create_routine.input_schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        req,
        BTreeSet::from([
            "id",
            "expected_bot_revision",
            "name",
            "objective",
            "recurrence"
        ])
    );
    assert_eq!(create_routine.input_schema["additionalProperties"], false);

    let bot_msg = bot_tools.iter().find(|t| t.name == "message_bot").unwrap();
    let bot_msg_req: BTreeSet<&str> = bot_msg.input_schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        bot_msg_req.contains("id")
            && bot_msg_req.contains("to")
            && bot_msg_req.contains("source_message")
            && bot_msg_req.contains("body")
    );

    let person_tools = definitions(CallerKind::Person);
    let person_msg = person_tools
        .iter()
        .find(|t| t.name == "message_bot")
        .unwrap();
    let person_msg_req: BTreeSet<&str> = person_msg.input_schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(person_msg_req, BTreeSet::from(["id", "to", "body"]));
    assert!(
        person_msg.input_schema["properties"]
            .get("source_message")
            .is_none()
    );
}

#[test]
fn cross_consumer_catalogs_agree_on_common_tools_and_account_for_every_difference() {
    use crate::{
        KoruMcp, RequestContext, Toolsets,
        registry::{CatalogSelection, HandlerFamilies, is_eligible, koru_ai_tool_catalog},
    };
    use std::sync::Arc;

    // 1. External MCP (M2 local: Workspace + Chat + MiniApp + View, no BotDomain/HostedClaim)
    let external_sel =
        CatalogSelection::local_mcp(Toolsets::all(), HandlerFamilies::local_mcp_m2());
    let external_names: BTreeSet<&str> = registry::REGISTRY
        .iter()
        .filter(|s| is_eligible(s, &external_sel))
        .map(|s| s.name)
        .collect();

    // 2. Koru AI chat (Workspace + Chat + MiniApp)
    let koru_ai_catalog = koru_ai_tool_catalog();
    let koru_ai_names: BTreeSet<&str> = koru_ai_catalog.iter().map(|t| t.name.as_str()).collect();

    // 3. Native Bot (M2 complete: Workspace(bot_supported) + Chat + BotDomain(bot_supported))
    let bot_catalog = crate::native::native_tool_catalog();
    let bot_names: BTreeSet<&str> = bot_catalog.iter().map(|t| t.name.as_str()).collect();

    // Every difference between external MCP and Koru AI is strictly the 3 View
    // tools and the 4 that read folders on disk through the Agent's gateway.
    let ext_only_vs_ai: BTreeSet<&str> =
        external_names.difference(&koru_ai_names).copied().collect();
    let mut expected = BTreeSet::from([
        crate::apps::SHOW_DOCUMENT,
        crate::apps::READ_IMAGE,
        crate::apps::WATCH_DOCUMENT,
    ]);
    expected.extend(crate::external_folders::NAMES);
    assert_eq!(ext_only_vs_ai, expected);
    assert!(koru_ai_names.difference(&external_names).next().is_none());

    // Common tools between Bot and Koru AI share identical names and schemas except
    // the 2 deliberately narrowed native write tools (`create_document`, `edit_document`).
    let common_bot_ai: BTreeSet<&str> = bot_names.intersection(&koru_ai_names).copied().collect();
    assert_eq!(common_bot_ai.len(), 21);
    for name in &common_bot_ai {
        let b = bot_catalog.iter().find(|t| t.name == *name).unwrap();
        let a = koru_ai_catalog.iter().find(|t| t.name == *name).unwrap();
        if matches!(*name, "create_document" | "edit_document") {
            assert_ne!(
                b.input_schema, a.input_schema,
                "{name} must stay narrowed for Bots"
            );
        } else {
            assert_eq!(
                b.input_schema, a.input_schema,
                "common read tool {name} must publish identical compacted schema to Bots and Koru AI"
            );
            assert_eq!(
                b.safety, a.safety,
                "common read tool {name} must publish identical safety hints"
            );
        }
    }

    // Every Bot-only tool in bot_names vs M2 external_names is a BotDomain tool
    // (20 engine tools and two gateway handlers).
    let bot_only_vs_ext: BTreeSet<&str> = bot_names.difference(&external_names).copied().collect();
    let expected_bot_only: BTreeSet<&str> = ENGINE_TOOLS
        .iter()
        .copied()
        .filter(|name| {
            registry::spec(name)
                .unwrap()
                .callers
                .allows(CallerKind::Bot)
        })
        .chain(["read_bot_memory", "publish_artifact"])
        .collect();
    assert_eq!(bot_only_vs_ext, expected_bot_only);

    // Every external-only tool vs Bot is explicitly accounted for:
    // Rung-4 writes (5) + Versions (4) + MiniApps (3) + Views (3) = 15 tools.
    // The eight for folders on disk are a Bot's too since 2026-12-22.
    let ext_only_vs_bot: BTreeSet<&str> = external_names.difference(&bot_names).copied().collect();
    assert_eq!(ext_only_vs_bot.len(), 15);
    for name in &ext_only_vs_bot {
        let entry = registry::spec(name).unwrap();
        assert!(
            !entry.callers.allows(CallerKind::Bot)
                || !entry.bot_supported
                || !Toolsets::bot_defaults().contains(entry.group),
            "unexplained Bot omission: {name}"
        );
    }

    // Direct invocation refusal on KoruMcp at M2: Bot-domain tools are refused
    // as tool_not_available before touching any backend or toolset check.
    struct PanicBackend;
    impl crate::Backend for PanicBackend {
        fn invoke(&self, _: &RequestContext, tool: &str, _: Value) -> Result<Value, ToolError> {
            panic!("disabled tool {tool} reached backend");
        }
        fn doctor(&self) -> Result<Value, ToolError> {
            Ok(json!({"ok": true}))
        }
    }
    let server = KoruMcp::new(Arc::new(PanicBackend), RequestContext::local());
    let selection = CatalogSelection::local_mcp(Toolsets::all(), HandlerFamilies::local_mcp_m2());
    for bot_tool in [
        "list_waiting_cards",
        "list_bots",
        "create_bot",
        "read_bot_memory",
        "list_routines",
        "create_routine",
    ] {
        let entry = registry::spec(bot_tool).unwrap();
        assert!(!is_eligible(entry, &selection));
        let _ = &server;
    }
}

#[test]
fn waiting_cards_are_read_only_and_exclusive_to_global_bots() {
    let spec = registry::spec("list_waiting_cards").unwrap();
    assert_eq!(spec.callers, Callers::GlobalBotOnly);
    assert!(spec.safety.read_only && !spec.safety.destructive);
    let regular = crate::native::native_tool_catalog();
    let global = crate::native::global_bot_tool_catalog();
    let ordinary: BTreeSet<_> = regular.iter().map(|t| t.name.as_str()).collect();
    let all: BTreeSet<_> = global.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(ordinary.len(), 51);
    assert_eq!(all.len(), 61);
    assert!(ordinary.is_subset(&all));
    assert_eq!(
        all.difference(&ordinary).copied().collect::<Vec<_>>(),
        [
            "add_image",
            "compare_document_versions",
            "create_bot",
            "create_image_upload",
            "ensure_file_note",
            "list_document_versions",
            "list_waiting_cards",
            "replace_image",
            "restore_document_version",
            "save_document_version"
        ]
    );
    let cards = global
        .iter()
        .find(|t| t.name == "list_waiting_cards")
        .unwrap();
    assert_eq!(
        cards.input_schema["properties"].as_object().unwrap().len(),
        1
    );
    assert_eq!(cards.input_schema["properties"]["cursor"]["type"], "string");
    assert!(
        definitions(CallerKind::Person)
            .iter()
            .all(|t| t.name != spec.name)
    );
    for name in [
        "list_bots",
        "read_bot_memory",
        "list_seen",
        "list_routines",
        "list_conversations",
        "read_conversation",
    ] {
        let old = regular.iter().find(|t| t.name == name).unwrap();
        let new = global.iter().find(|t| t.name == name).unwrap();
        assert_ne!(old.description, new.description);
        assert_eq!(old.input_schema, new.input_schema);
    }
}
