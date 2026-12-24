// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeSet;

use super::*;
use crate::{KoruMcp, published_schema};

#[test]
fn registry_names_are_unique_and_cover_every_published_tool_family() {
    let mut names = BTreeSet::new();
    for entry in REGISTRY {
        assert!(
            names.insert(entry.name),
            "duplicate registry entry: {}",
            entry.name
        );
    }

    // Every router tool is registered as Workspace or Chat with matching safety.
    let mut router = KoruMcp::tool_router();
    published_schema::compact_router(&mut router);
    for tool in router.list_all() {
        let entry = spec(tool.name.as_ref())
            .unwrap_or_else(|| panic!("router tool {} missing from REGISTRY", tool.name));
        assert!(
            matches!(
                entry.family,
                HandlerFamily::Workspace | HandlerFamily::Chat | HandlerFamily::DiskFolders
            ),
            "unexpected family for router tool {}: {:?}",
            tool.name,
            entry.family
        );
        assert!(
            entry.policy.is_some(),
            "router tool {} must carry a ToolPolicy",
            tool.name
        );
        let annotations = tool.annotations.unwrap_or_default();
        assert_eq!(
            entry.safety.read_only,
            annotations.read_only_hint.unwrap_or(false),
            "read_only mismatch for {}",
            tool.name
        );
        assert_eq!(
            entry.safety.destructive,
            annotations.destructive_hint.unwrap_or(false),
            "destructive mismatch for {}",
            tool.name
        );
        assert_eq!(
            entry.safety.open_world,
            annotations.open_world_hint.unwrap_or(false),
            "open_world mismatch for {}",
            tool.name
        );
    }

    // Every view tool is registered as PersonOnly + View in Docs.
    for view in apps::app_tools() {
        let entry = spec(view.name.as_ref())
            .unwrap_or_else(|| panic!("view tool {} missing from REGISTRY", view.name));
        assert_eq!(entry.group, Toolset::Docs);
        assert_eq!(entry.callers, Callers::PersonOnly);
        assert_eq!(entry.family, HandlerFamily::View);
        assert!(!entry.bot_supported);
    }

    // Every hosted claim tool is registered as PersonOnly + HostedClaim in Docs.
    for claim in hosted::claim_tools() {
        let entry = spec(&claim.name)
            .unwrap_or_else(|| panic!("claim tool {} missing from REGISTRY", claim.name));
        assert_eq!(entry.group, Toolset::Docs);
        assert_eq!(entry.callers, Callers::PersonOnly);
        assert_eq!(entry.family, HandlerFamily::HostedClaim);
        assert!(!entry.bot_supported);
    }

    // Every mini-app tool is registered as PersonOnly + MiniApp in MiniApps.
    for name in mini_apps::NAMES {
        let entry = spec(name).unwrap_or_else(|| panic!("mini-app {name} missing from REGISTRY"));
        assert_eq!(entry.group, Toolset::MiniApps);
        assert_eq!(entry.callers, Callers::PersonOnly);
        assert_eq!(entry.family, HandlerFamily::MiniApp);
        assert!(!entry.bot_supported);
    }
}

#[test]
fn eleven_toolset_bits_are_distinct_and_bot_defaults_match_q4() {
    assert_eq!(Toolset::ALL.len(), 11);
    let mut bits = BTreeSet::new();
    for set in Toolset::ALL {
        let single = Toolsets::from_toolsets([set]);
        assert!(single.contains(Toolset::Core));
        assert!(single.contains(set));
        assert!(bits.insert(set.name()));
    }
    let bot = Toolsets::bot_defaults();
    for on in [
        Toolset::Core,
        Toolset::Docs,
        Toolset::Files,
        Toolset::Tasks,
        Toolset::Chat,
        Toolset::Routines,
        Toolset::Memory,
        Toolset::Bots,
    ] {
        assert!(bot.contains(on), "{on} must be enabled in bot_defaults");
    }
    for off in [Toolset::Versions, Toolset::MiniApps] {
        assert!(!bot.contains(off), "{off} must be off in bot_defaults");
    }
}

#[test]
fn eligibility_separates_device_host_from_handler_families_and_callers() {
    let koru_ai = CatalogSelection::koru_ai();
    assert!(koru_ai.capabilities.is_device());
    assert!(is_eligible(spec("read_document").unwrap(), &koru_ai));
    assert!(is_eligible(spec("list_chats").unwrap(), &koru_ai));
    assert!(is_eligible(
        spec(koru_ai_core::mini_apps::CREATE_TOOL).unwrap(),
        &koru_ai
    ));
    assert!(!is_eligible(spec(apps::SHOW_DOCUMENT).unwrap(), &koru_ai));
    assert!(!is_eligible(
        spec(hosted::CLAIM_DOCUMENT).unwrap(),
        &koru_ai
    ));

    let bot = CatalogSelection::bot_native();
    assert!(bot.capabilities.is_device());
    assert!(is_eligible(spec("list_tasks").unwrap(), &bot));
    assert!(is_eligible(spec("list_task_lists").unwrap(), &bot));
    assert!(is_eligible(spec("create_task").unwrap(), &bot));
    assert!(is_eligible(spec("update_task").unwrap(), &bot));
    assert!(is_eligible(spec("delete_task").unwrap(), &bot));
    assert!(is_eligible(spec("create_task_list").unwrap(), &bot));
    assert!(is_eligible(spec("update_task_list").unwrap(), &bot));
    assert!(is_eligible(spec("read_file").unwrap(), &bot));
    assert!(is_eligible(spec("list_chats").unwrap(), &bot));
    assert!(!is_eligible(spec("ensure_file_note").unwrap(), &bot));
    assert!(!is_eligible(spec("save_document_version").unwrap(), &bot));
    assert!(!is_eligible(
        spec(koru_ai_core::mini_apps::CREATE_TOOL).unwrap(),
        &bot
    ));
    assert!(!is_eligible(spec(apps::SHOW_DOCUMENT).unwrap(), &bot));
    assert!(!is_eligible(spec(hosted::CLAIM_DOCUMENT).unwrap(), &bot));

    let hosted_rung1 = CatalogSelection::hosted(HostCapabilities::rung1());
    assert!(!hosted_rung1.capabilities.is_device());
    assert!(is_eligible(
        spec(hosted::CLAIM_DOCUMENT).unwrap(),
        &hosted_rung1
    ));
    assert!(!is_eligible(spec("update_task").unwrap(), &hosted_rung1));
}

#[test]
fn koru_ai_catalog_contains_each_mini_app_once_and_no_views_or_claims() {
    let catalog = koru_ai_tool_catalog();
    let mut seen = BTreeSet::new();
    for tool in &catalog {
        assert!(
            seen.insert(tool.name.as_str()),
            "duplicate tool in koru_ai_tool_catalog: {}",
            tool.name
        );
    }
    for mini_app in mini_apps::NAMES {
        assert_eq!(
            catalog.iter().filter(|tool| tool.name == *mini_app).count(),
            1,
            "mini-app {mini_app} must appear exactly once"
        );
    }
    for forbidden in [
        apps::SHOW_DOCUMENT,
        apps::READ_IMAGE,
        apps::WATCH_DOCUMENT,
        hosted::CLAIM_DOCUMENT,
        hosted::RELEASE_DOCUMENT,
    ] {
        assert!(
            !seen.contains(forbidden),
            "{forbidden} must not appear in koru_ai_tool_catalog"
        );
    }
}
