// SPDX-License-Identifier: MPL-2.0

use koru_ai_core::bots::{BotCommand, BotFolderChoice};
use koru_ai_core::{AiProviderId, ModelSelection, ReasoningChoice};
use koru_ai_ui::agent_catalog::config::picker::{Listing, Readiness};
use koru_draw::brand::ProfileMark;
use koru_draw::icons;
use koru_store_core::ids::WorkspaceId;

use super::*;
use crate::bots::creation::{CreateForm, NEW_BOT_PERMISSION};
use crate::bots::settings::ModelDraft;

fn offers<'a>(ids: &[&'a str]) -> Vec<ModeOffer<'a>> {
    ids.iter()
        .map(|id| ModeOffer {
            id: *id,
            name: None,
            description: None,
        })
        .collect()
}

fn agent(id: &'static str, hidden: bool, readiness: Option<Readiness>) -> Agent<'static, String> {
    Agent {
        id: id.to_owned(),
        key: None,
        label: id,
        mark: ProfileMark::Glyph(icons::ROBOT),
        readiness,
        hidden,
        listing: Listing::Loading,
    }
}

#[test]
fn both_creation_paths_request_full_access_only_when_offered() {
    assert_eq!(NEW_BOT_PERMISSION, NewChatPermission::Yolo);
    assert_eq!(FIRST_BOT_PERMISSION, NEW_BOT_PERMISSION);
    for (agent, ids, expected) in [
        (
            "agent-claude",
            vec!["default", "auto", "bypassPermissions"],
            "bypassPermissions",
        ),
        (
            "agent-codex",
            vec!["ask", "auto-review", "full-access"],
            "full-access",
        ),
        ("agent-new", vec!["suggest", "yolo"], "yolo"),
        ("agent-opencode", vec!["build", "plan"], "build"),
        ("agent-claude", vec!["default", "auto"], "default"),
    ] {
        let modes = offers(&ids);
        assert_eq!(
            starting_mode(agent, &modes, Some(ids[0])).as_deref(),
            Some(expected)
        );
    }
    assert_eq!(starting_mode("agent-new", &[], None), None);
}

/// **The first agent of the list**, in the order it is given, whatever its
/// readiness; one the person turned off is passed over.
#[test]
fn a_new_bot_starts_on_the_first_agent_of_the_list_that_is_not_turned_off() {
    let listed = [
        agent("agent-codex", false, Some(Readiness::NotInstalled)),
        agent("agent-claude", false, Some(Readiness::Ready)),
        agent("agent-opencode", false, None),
    ];
    // The first, not the first ready one: the person sees its readiness.
    assert_eq!(default_agent(&listed).as_deref(), Some("agent-codex"));
    let first_off = [
        agent("agent-codex", true, Some(Readiness::Ready)),
        agent("agent-claude", false, None),
    ];
    assert_eq!(default_agent(&first_off).as_deref(), Some("agent-claude"));
    // None to start on: the dialog refuses in words, it does not guess.
    let all_off = [agent("agent-codex", true, None)];
    assert_eq!(default_agent(&all_off), None);
    assert_eq!(default_agent::<String>(&[]), None);
}

/// **A folder of the Bot's own under Koru's local data**, exactly where
/// the Bot's owner makes a managed folder. Asking where it would be is path
/// arithmetic: no folder is named into existence (and no test touches disk).
#[test]
fn the_default_folder_is_the_owners_managed_folder_under_the_channel_root() {
    let channel = Path::new("R").join("Koru").join("dev");
    let bot = BotId::mint();
    let folder = default_folder(&channel, bot);
    assert_eq!(
        folder,
        channel
            .join("bots")
            .join(bot.to_storage())
            .join("workspace")
    );
    assert!(folder.starts_with(&channel));
    // Per Bot: two Bots never share one.
    assert_ne!(folder, default_folder(&channel, BotId::mint()));
    // Stable for a Bot: the dialog can show it again and again.
    assert_eq!(folder, default_folder(&channel, bot));
}

/// **The dialog's Create**, through the unchanged form: the first agent,
/// Full access, the managed folder and the picked face.
#[test]
fn the_dialogs_defaults_reach_the_creation_command() {
    let listed = [
        agent("agent-codex", false, None),
        agent("agent-claude", false, None),
    ];
    let provider = default_agent(&listed).unwrap();
    let codex = offers(&["ask", "auto-review", "full-access"]);
    let mut form = CreateForm::new(WorkspaceId::new());
    form.edit_name("  Scout ");
    form.edit_model(ModelDraft {
        model: ModelSelection {
            provider: AiProviderId::parse(provider.clone()).unwrap(),
            requested_model: "default".to_owned(),
            default_reasoning: ReasoningChoice::Default,
        },
        mode: None,
        fast: None,
    });
    // A face outside the table is not taken; one inside is.
    assert!(!form.choose_avatar(Some(koru_draw::face::ALL_FACES)));
    assert!(form.choose_avatar(Some(9)));
    let Some(BotCommand::CreateBotWithRole {
        config,
        folder,
        role,
        ..
    }) = form.create(starting_mode(&provider, &codex, None))
    else {
        panic!("the dialog's draft creates");
    };
    assert_eq!(config.name, "Scout");
    assert_eq!(config.model.provider.as_str(), "agent-codex");
    assert_eq!(config.mode.as_deref(), Some("full-access"));
    assert_eq!(config.avatar, Some(9));
    assert_eq!(folder, BotFolderChoice::Managed {});
    // The Role page is made empty, titled by the name, for setup to fill.
    assert_eq!(
        role,
        koru_ai_core::bots::BotRoleInput::Authored {
            title: "Scout".to_owned(),
            markdown: String::new(),
        }
    );
    // Once sent, the face cannot change under the same request.
    assert!(!form.choose_avatar(Some(3)));
}

/// A draft that picks no face sends none: the Bot wears the default one.
#[test]
fn a_draft_with_no_face_sends_no_avatar() {
    let mut form = CreateForm::new(WorkspaceId::new());
    form.edit_name("Scout");
    form.edit_model(ModelDraft {
        model: ModelSelection {
            provider: AiProviderId::parse("agent-codex").unwrap(),
            requested_model: "default".to_owned(),
            default_reasoning: ReasoningChoice::Default,
        },
        mode: None,
        fast: None,
    });
    assert!(form.choose_avatar(Some(4)));
    assert!(form.choose_avatar(None));
    let Some(BotCommand::CreateBotWithRole { config, .. }) = form.create(None) else {
        panic!("creates");
    };
    assert_eq!(config.avatar, None);
    let json = serde_json::to_string(&config).unwrap();
    assert!(!json.contains("avatar"), "{json}");
}
