// SPDX-License-Identifier: MPL-2.0

//! **The simplified product, end to end in the container.**
//!
//! Every other suite in this crate runs with every surface on — the
//! `koru-features/testing` default, so the tests written before the flags
//! keep exercising tasks, agents, Koru AI, reminders and Koru Cloud. These
//! tests opt into the build a release ships with nothing baked
//! (`Features::ALL_OFF`) on their own thread, and prove what a person can
//! reach: documents, files and shell sessions, and nothing behind a flag.
//! See guide/contributing/FEATURE-FLAGS.md.

use super::*;
use crate::mainview::harness::*;
use crate::panes::explore::NavigatorMode;
use crate::panes::explore::rail::{Bucket, RailTarget};
use koru_features::{Features, testing};
use koru_session_profiles::built_in_profiles;
use koru_session_protocol::{ProfileKind, SessionId};
use koru_workspace_host::{Settings, TabRef, TasksTabRef};

fn off<R>(body: impl FnOnce() -> R) -> R {
    testing::with(Features::ALL_OFF, body)
}

/// The shells a person can start are never agents, and a row this build hides
/// is refused even when it is asked for by name rather than picked from a menu.
#[test]
fn a_build_without_agents_starts_shells_only() {
    off(|| {
        let (mut v, _workspace) = on_document();
        let shells = context_menu::shown(context_menu::shell_plus_items());
        assert!(!shells.is_empty(), "the shells are all there");
        let profiles = built_in_profiles();
        for row in &shells {
            if let MenuAction::TerminalProfile(index) = row {
                assert_ne!(profiles[*index].kind, ProfileKind::Agent);
            }
        }
        assert!(context_menu::shown(context_menu::agent_profile_items()).is_empty());

        let before = v.tabs().len();
        for hidden in [
            MenuAction::OpenInChat,
            MenuAction::AssignTask,
            MenuAction::NewAgent,
        ] {
            assert!(
                !v.run_menu_action(MenuSubject::NewTab, hidden),
                "{hidden:?} ran"
            );
        }
        if let Some(agent) = profiles
            .iter()
            .position(|profile| profile.kind == ProfileKind::Agent)
        {
            assert!(!v.run_menu_action(MenuSubject::NewTab, MenuAction::TerminalProfile(agent)));
            assert!(!v.open_session_tab_for_profile(agent, None));
        }
        assert_eq!(v.tabs().len(), before, "nothing opened");
    });
}

/// Every door a hidden tab or pane opens by says no: the Tasks and Reminders
/// tabs, an AI chat tab, the AI pane, a Run tab, the Tasks view a due chip
/// would reveal, and the delegation modal.
#[test]
fn hidden_tabs_and_panes_do_not_open() {
    off(|| {
        let (mut v, mut workspace) = on_document();
        let before = v.tabs().len();
        assert!(!v.open_tasks_tab(RailTarget::Bucket(Bucket::Today), false));
        assert!(!v.open_tasks_tab(RailTarget::Reminders, true));
        assert!(!v.open_ai_chat_tab());
        assert!(!v.toggle_ai());
        assert!(!v.ai_panel.is_open());
        assert!(!v.open_run_tab(koru_delegate_core::RunId::mint()));
        assert!(!v.open_all_reminders());
        let task = a_document(&mut workspace.ws, "a task");
        assert!(!v.reveal_task_in_tasks_view(&workspace.ws, task));
        assert_eq!(v.tabs().len(), before, "no tab opened");
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Library);
    });
}

/// The context column offers History alone: no Tasks, no Reminders, no
/// Cloud sync — and so no tab row, because one tab is a button that does
/// nothing.
#[test]
fn the_context_column_offers_history_alone() {
    off(|| {
        use crate::panes::context::{ContextView, Section};
        assert_eq!(Section::visible(), [Section::History]);
        assert!(
            ContextView::section_rects(koru_draw::geometry::Rect::new(0.0, 0.0, 320.0, 600.0))
                .is_empty()
        );
        let mut view = ContextView::default();
        assert!(!view.select(Section::Tasks));
        assert!(!view.select(Section::CloudSync));
        assert_eq!(view.section(), Section::History);
    });
}

/// **A session written by a build that showed everything** comes back as
/// this build's product: the Tasks, Reminders and agent-session tabs are
/// dropped, the shell session and Welcome stay, the explore column reopens
/// on Documents rather than Tasks, and the AI pane stays shut.
#[test]
fn a_restored_session_drops_what_this_build_hides() {
    off(|| {
        let (_, workspace) = on_document();
        let profiles = built_in_profiles();
        let shell = profiles
            .iter()
            .find(|profile| profile.kind == ProfileKind::Shell)
            .expect("a shell profile");
        let mut settings = Settings::default();
        settings.tabs = vec![
            (TabRef::Welcome, 0.0),
            (TabRef::Tasks(TasksTabRef::Bucket("later")), 0.0),
            (TabRef::Tasks(TasksTabRef::Reminders), 0.0),
            (
                TabRef::Session {
                    session: SessionId::mint(),
                    profile: shell.id.clone(),
                    recovery: None,
                },
                0.0,
            ),
        ];
        if let Some(agent) = profiles
            .iter()
            .find(|profile| profile.kind == ProfileKind::Agent)
        {
            settings.tabs.push((
                TabRef::Session {
                    session: SessionId::mint(),
                    profile: agent.id.clone(),
                    recovery: None,
                },
                0.0,
            ));
        }
        settings.navigator_mode = "tasks".into();
        settings.ai_open = true;
        let mut v = MainView::new();
        View::restore(&mut v, &workspace, &settings);
        let kinds: Vec<&'static str> = v
            .tabs()
            .iter()
            .map(|tab| match &tab.view {
                TabView::Welcome(_) => "welcome",
                TabView::Session(_) => "session",
                TabView::Tasks(_) => "tasks",
                TabView::Reminders(_) => "reminders",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["welcome", "session"]);
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Library);
        assert!(!v.ai_panel.is_open());
    });
}

/// The same session with every surface on brings every tab back — the
/// control for the test above, so a restore that dropped everything would
/// not pass for one that drops the right things.
#[test]
fn with_every_surface_on_the_same_session_comes_back_whole() {
    let (_, workspace) = on_document();
    let mut settings = Settings::default();
    settings.tabs = vec![
        (TabRef::Welcome, 0.0),
        (TabRef::Tasks(TasksTabRef::Bucket("later")), 0.0),
    ];
    let mut v = MainView::new();
    View::restore(&mut v, &workspace, &settings);
    assert!(
        v.tabs()
            .iter()
            .any(|tab| matches!(tab.view, TabView::Tasks(_)))
    );
}

/// The Manage tab with Koru Cloud hidden: no *Koru Cloud* row in its nav,
/// and asking for the Cloud page — which is what *Manage profiles…* does
/// before the window knows its Profile — lands somewhere else.
#[test]
fn the_cloud_page_is_unreachable() {
    off(|| {
        let (mut v, _workspace) = on_document();
        assert!(v.open_manage(crate::manage::Page::Cloud));
        let TabView::Settings(crate::settings_view::SettingsView { manage: view, .. }) =
            &v.tabs().active_tab().view
        else {
            panic!("the Manage tab is in front");
        };
        assert_ne!(view.page(), Some(crate::manage::Page::Cloud));
    });
}

/// **Socials with `ENABLE_SOCIALS` off**: the one door a Socials tab opens by
/// says no — the `+` row, Explore's mode and its chord, *New social post*
/// from a document — no tab or navigator appears, and the tab and node menus
/// have no *New social post* row. The publisher in the Agent is not a door
/// and is not asked (ADR-450).
#[test]
fn socials_does_not_open() {
    off(|| {
        let (mut v, mut workspace) = on_document();
        let before = v.tabs().len();
        assert!(!v.open_socials_tab());
        if let Some(document) = v.active_document {
            assert!(!v.social_post_from_document(document));
        }
        v.key(
            &mut workspace.ws,
            &winit::keyboard::Key::Character("8".into()),
            Some("8"),
            koru_keys::VIEW,
        );
        assert_eq!(v.explore.navigator_mode(), NavigatorMode::Library);
        assert!(
            !v.tabs()
                .iter()
                .any(|tab| matches!(tab.view, TabView::Socials(_)))
        );
        assert_eq!(v.tabs().len(), before, "no tab opened");
        assert!(
            !context_menu::shown(context_menu::node_items(1)).contains(&MenuAction::NewSocialPost)
        );
        assert!(!MenuAction::NewSocialPost.shown_in_product());
    });
}

#[test]
fn assignments_replace_delegation_even_when_agent_views_ship() {
    testing::with(Features::ALL_ON, || {
        assert!(MenuAction::AssignTask.shown_in_product());
        assert!(MenuAction::AssignDocument.shown_in_product());
        assert!(koru_document::context_menu::Choice::AssignToBot.shown_in_product());
    });
}

#[test]
fn assignments_ship_with_bots_while_reruns_require_agent_views() {
    let chat_ships = Features {
        agent_views: false,
        ..Features::ALL_ON
    };
    testing::with(chat_ships, || {
        let (mut v, _workspace) = on_document();

        assert!(MenuAction::AssignTask.shown_in_product());
        assert_eq!(
            MenuAction::AssignTask.label(),
            koru_i18n::t(crate::format::lang(), koru_i18n::Key::AssignToBot)
        );
        assert!(koru_document::context_menu::Choice::AssignToBot.shown_in_product());
        assert!(!koru_keys::ShortcutId::Delegate.shown_in_product());
        for kept in [
            MenuAction::OpenRunResult(0),
            MenuAction::DeleteRun,
            MenuAction::ScheduleEdit,
            MenuAction::DeleteAiChat,
        ] {
            assert!(kept.shown_in_product(), "{kept:?} stays");
        }

        assert!(!v.begin_test_rerun());
        assert!(!v.delegation_open());
    });
    testing::with(
        Features {
            agents: false,
            ..Features::ALL_ON
        },
        || {
            assert!(!MenuAction::AssignTask.shown_in_product());
            assert!(!koru_document::context_menu::Choice::AssignToBot.shown_in_product());
            assert!(!koru_keys::ShortcutId::Delegate.shown_in_product());
        },
    );
}

/// **`KORU_ENABLE_CODE=0` hides Koru Projects (`code: false`) while agents,
/// Chats and Bots stay on**: the Projects rail icon disappears, restoring
/// `"code"` or `"agents"` falls back to Documents, every project tab/worktree
/// door refuses, and Projects-only menu actions are hidden while
/// agent/chat/bot actions remain. No channel ships this way any more; the
/// switch is what is left of it.
#[test]
fn projects_switched_off_hide_while_agents_chats_and_bots_stay() {
    let projects_off = Features {
        code: false,
        ..Features::ALL_ON
    };
    testing::with(projects_off, || {
        assert!(!NavigatorMode::Code.shown_in_product());
        assert!(NavigatorMode::Chats.shown_in_product());
        assert!(NavigatorMode::Bots.shown_in_product());

        for saved_mode in ["code", "agents"] {
            let (_, workspace) = on_document();
            let mut settings = Settings::default();
            settings.navigator_mode = saved_mode.into();
            let mut restored = MainView::new();
            View::restore(&mut restored, &workspace, &settings);
            assert_eq!(
                restored.explore.navigator_mode(),
                NavigatorMode::Library,
                "saved {saved_mode:?} must fall back to the Library when Projects is off"
            );
        }

        let (mut v, _workspace) = on_document();
        let before = v.tabs().len();
        let pid = koru_session_protocol::ProjectId::mint();
        assert!(!v.open_code_home_tab(false));
        assert!(!v.request_open_project_folder());
        assert!(!v.open_new_worktree_tab(pid));
        assert!(!v.open_code_home_for_new_session(pid, "/tmp/wt", "wt", None));
        assert!(!v.open_code_file_tab(std::path::PathBuf::from("/tmp/wt/README.md")));
        assert!(!v.open_worktree_row(pid, "/tmp/wt".into()));
        assert!(!v.active_tab_has_code_files_pane());
        assert_eq!(v.tabs().len(), before, "no Code tab opened");

        for hidden in [
            MenuAction::SetProjectFolder,
            MenuAction::DeleteProject,
            MenuAction::CodeNewWorktree,
            MenuAction::CodeRemoveWorktree,
            MenuAction::CodeNewSession,
            MenuAction::CodeOpenTerminalHere,
            MenuAction::CodeShowInFolder,
            MenuAction::CodeCopyPath,
            MenuAction::CodeViewInGitHub,
            MenuAction::CodeResetWorktreeOrder,
            MenuAction::CodeResetSessionOrder,
            MenuAction::CodeHideInactiveWorktrees(false),
            MenuAction::CodeCollapseAll,
            MenuAction::CodeExpandAll,
            MenuAction::SwitchToChatUi,
            MenuAction::SwitchToTerminalUi,
        ] {
            assert!(!hidden.shown_in_product(), "{hidden:?} must be hidden");
        }
        for kept in [MenuAction::NewAgent, MenuAction::DeleteAiChat] {
            assert!(kept.shown_in_product(), "{kept:?} stays with Projects off");
        }
    });
}

/// **Mini-apps with `ENABLE_MINI_APPS` off**: even with Koru AI on, no chat
/// pane or chat tab offers mini-apps, rail pins and the pin overflow menu stay
/// hidden, and mini-app pin/artifact doors refuse without disturbing chat.
#[test]
fn mini_apps_stay_hidden_and_disabled_when_flag_is_off() {
    let without_mini_apps = Features {
        mini_apps: false,
        ..Features::ALL_ON
    };
    testing::with(without_mini_apps, || {
        let (mut v, _workspace) = on_document();
        assert!(v.toggle_ai());
        assert!(v.open_ai_chat_tab());
        assert!(!v.open_pending_mini_apps());

        let pin = koru_settings::pins::Pin {
            id: koru_settings::pins::PinId(42),
            family: "fam".into(),
            version: uuid::Uuid::new_v4().to_string(),
            title: "Pinned mini app".into(),
        };
        v.explore.replace_mini_app_pins(vec![pin.clone()]);
        v.explore.pins_menu_needed = true;
        let rail = v.explore.rail_model_at(800.0);
        assert!(
            rail.pins.is_empty(),
            "pinned mini-apps and pin overflow stay hidden from the rail"
        );
        assert!(!v.open_mini_app_pin(pin.id));
        assert!(!v.open_mini_app_pins(Some(pin.id)));
        assert!(v.mini_app_pins.menu.is_none());

        assert!(v.maintain_mini_app_pins());
        assert!(v.explore.mini_app_pins.is_empty());
        assert!(!v.explore.pins_menu_needed);
        assert!(!v.maintain_mini_app_pins());
    });
}
