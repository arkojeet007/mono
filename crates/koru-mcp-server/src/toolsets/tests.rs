// SPDX-License-Identifier: MPL-2.0

use super::*;
use crate::{KoruMcp, published_schema};

/// Every tool as the supervised M3 bridge publishes it (router + mini-apps +
/// Person Bot-domain tools), compacted, by name.
fn published() -> Vec<rmcp::model::Tool> {
    let mut router = KoruMcp::tool_router();
    published_schema::compact_router(&mut router);
    let mut tools = router.list_all();
    tools.extend(crate::mini_apps::tools());
    tools.extend(crate::bot_tools::rmcp_tools(crate::CallerKind::Person));
    tools
}

/// Each toolset's bytes in the reply: its tools, each serialized as it is
/// sent, plus a separator each.
fn measured() -> Vec<(Toolset, usize, usize)> {
    let tools = published();
    Toolset::ALL
        .into_iter()
        .map(|set| {
            let in_set: Vec<_> = tools
                .iter()
                .filter(|tool| Toolset::of(&tool.name) == Some(set))
                .collect();
            let bytes = in_set
                .iter()
                .map(|tool| serde_json::to_vec(tool).expect("tool JSON").len() + 1)
                .sum();
            (set, in_set.len(), bytes)
        })
        .collect()
}

#[test]
fn every_published_tool_is_in_exactly_one_toolset() {
    let routed: Vec<String> = published()
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    for name in &routed {
        let group = Toolset::of(name);
        assert!(group.is_some(), "{name} is not registered in any toolset");
    }
    for set in Toolset::ALL {
        for tool in set.tools() {
            assert!(
                routed.iter().any(|name| name == tool),
                "the {set} toolset names {tool}, which is no published tool"
            );
        }
    }
    for tool in crate::bot_tools::PERSON_BOT_TOOLS {
        assert!(
            routed.iter().any(|name| name == tool),
            "Person Bot tool {tool} is missing from published tools"
        );
    }
}

#[test]
fn toolsets_parse_strictly_and_always_include_core() {
    let docs_tasks = Toolsets::parse("docs,tasks").expect("docs,tasks");
    assert_eq!(
        docs_tasks.enabled().collect::<Vec<_>>(),
        [Toolset::Core, Toolset::Docs, Toolset::Tasks]
    );
    assert_eq!(docs_tasks.to_string(), "core, docs, tasks");
    assert_eq!(
        Toolsets::parse(" chat , docs ").expect("spaces around names"),
        Toolsets::parse("docs,chat").expect("docs,chat")
    );
    assert_eq!(
        Toolsets::parse("core")
            .expect("core alone")
            .enabled()
            .count(),
        1
    );
    assert!(
        Toolsets::parse(
            "core,docs,files,versions,tasks,chat,mini-apps,folders,routines,memory,bots"
        )
        .expect("every name")
        .is_all()
    );
    assert!(Toolsets::default().is_all());
    for bad in ["", ",", "docs,", "doc", "docs,Tasks", "all", "conversation"] {
        assert!(Toolsets::parse(bad).is_err(), "{bad:?} was accepted");
    }
    let unknown = Toolsets::parse("docs,taks").unwrap_err();
    assert!(
        unknown.contains("\"taks\"") && unknown.contains("tasks"),
        "{unknown}"
    );
}

#[test]
fn a_tool_whose_toolset_is_off_is_refused_with_its_toolset_and_the_flag() {
    let docs = Toolsets::parse("docs").expect("docs");
    assert!(docs.refusal("edit_document").is_none());
    assert!(docs.refusal("get_documentation").is_none(), "core is on");
    assert!(docs.refusal("no_such_tool").is_none(), "the router answers");
    let refusal = docs.refusal("update_task").expect("tasks is off");
    assert_eq!(
        refusal.is_error,
        Some(true),
        "a tool result, marked an error"
    );
    let error = refusal.structured_content.expect("the error object");
    assert_eq!(error["code"], "toolset_disabled");
    let message = error["message"].as_str().expect("a message");
    assert!(message.contains("update_task"), "{message}");
    assert!(message.contains("tasks toolset"), "{message}");
    assert!(message.contains("toolsets on: core, docs"), "{message}");
    assert!(message.contains("--toolsets docs,tasks"), "{message}");
    let details = &error["details"];
    assert_eq!(details["tool"], "update_task");
    assert_eq!(details["toolset"], "tasks");
    assert_eq!(details["enabled_toolsets"], json!(["core", "docs"]));
    assert_eq!(details["toolsets_flag"], "docs,tasks");
    // The text block a client without structured content reads says it too.
    let text = serde_json::to_string(&refusal.content).expect("content JSON");
    assert!(text.contains("--toolsets docs,tasks"), "{text}");
}

#[test]
fn the_note_says_which_toolsets_are_on_only_when_some_are_off() {
    assert_eq!(Toolsets::all().note(), None);
    let note = Toolsets::parse("docs,tasks")
        .expect("docs,tasks")
        .note()
        .expect("narrowed");
    assert!(note.contains("core, docs, tasks"), "{note}");
    assert!(
        note.contains("files, versions, chat, mini-apps, folders, routines, memory, bots are off"),
        "{note}"
    );
}

/// Each toolset's share of `tools/list` stays within its budget, so growth
/// in one group is a decision about that group. The total, through the real
/// `tools/list` path, is `the_published_tool_list_is_compact_and_within_its_budget`.
#[test]
fn each_toolset_is_within_its_budget() {
    let sizes = measured();
    let table: Vec<String> = sizes
        .iter()
        .map(|(set, tools, bytes)| {
            format!(
                "{set}: {tools} tools, {bytes} bytes, ~{} tokens",
                bytes.div_ceil(4)
            )
        })
        .collect();
    println!("{}", table.join("\n"));
    for (set, _, bytes) in &sizes {
        let budget = BUDGETS
            .iter()
            .find(|(budgeted, _)| budgeted == set)
            .map(|(_, budget)| *budget)
            .unwrap_or_else(|| panic!("missing budget entry for {set}"));
        assert!(
            *bytes < budget,
            "the {set} toolset is {bytes} bytes, over its {budget}-byte budget\n{}",
            table.join("\n")
        );
    }
}

/// Complete Bot-default catalog (51 tools: 21 native workspace/chat/task
/// tools, 8 for folders on disk, 20 engine tools and 2 gateway tools,
/// including `operation_id` on narrowed native writes), measured per group
/// and held under `BOT_DEFAULT_BUDGET`.
#[test]
fn bot_default_catalog_is_within_its_budget() {
    measure_bot_catalog(crate::native::native_tool_catalog(), 51, BOT_DEFAULT_BUDGET);
}

#[test]
fn bot_global_catalog_is_measured_separately() {
    measure_bot_catalog(
        crate::native::global_bot_tool_catalog(),
        61,
        BOT_GLOBAL_BUDGET,
    );
}

fn measure_bot_catalog(mut tools: Vec<crate::WorkspaceTool>, count: usize, budget: usize) {
    assert_eq!(tools.len(), count);
    let mut by_group: std::collections::BTreeMap<&'static str, (usize, usize)> =
        std::collections::BTreeMap::new();
    let mut total_bytes = 0usize;
    let mut operations = tools
        .iter()
        .filter(|tool| crate::native::requires_operation_id(&tool.name))
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>();
    operations.sort_unstable();
    assert_eq!(
        operations,
        if count == 51 {
            vec!["create_document", "edit_document"]
        } else {
            vec![
                "add_image",
                "create_document",
                "edit_document",
                "ensure_file_note",
                "replace_image",
                "restore_document_version",
                "save_document_version",
            ]
        }
    );
    for tool in &mut tools {
        if crate::native::requires_operation_id(&tool.name) {
            tool.input_schema["properties"]["operation_id"] = json!({
                "type": "string",
                "format": "uuid",
                "description": "New UUID v4 for a new logical write. Reuse this exact ID only to query or retry the same intent; never change its arguments."
            });
            tool.input_schema["required"]
                .as_array_mut()
                .expect("native write required fields")
                .push(serde_json::Value::String("operation_id".into()));
        }
        let wire = json!({
            "name": tool.name,
            "description": tool.description,
            "inputSchema": tool.input_schema,
        });
        let bytes = serde_json::to_vec(&wire).expect("bot tool JSON").len() + 1;
        let group = Toolset::of(&tool.name).expect("registered").name();
        let entry = by_group.entry(group).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += bytes;
        total_bytes += bytes;
    }
    for (group, (count, bytes)) in &by_group {
        println!(
            "bot[{group}]: {count} tools, {bytes} bytes, ~{} tokens",
            bytes.div_ceil(4)
        );
    }
    println!(
        "bot[total]: {} tools, {total_bytes} bytes, ~{} tokens",
        tools.len(),
        total_bytes.div_ceil(4)
    );
    assert!(
        total_bytes <= budget,
        "The {count}-tool Bot catalog is {total_bytes} bytes, over its {budget}-byte budget"
    );
}
