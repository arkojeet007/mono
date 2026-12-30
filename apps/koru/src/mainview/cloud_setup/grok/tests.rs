// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::{
    AiProviderId, Chat, ProfileId, Timestamp,
    bots::{BotChatLabel, BotConversation, BotId},
};
use koru_store_core::ids::WorkspaceId;

#[test]
fn bulk_cloud_move_keeps_the_selected_pod_and_mode_as_capacity_changes() {
    let id = Uuid::new_v4();
    let mut pod = koru_agent_wire::BotPod {
        bots: Vec::new(),
        id: id.to_string(),
        name: "Pod B".into(),
        status: "online".into(),
        region: "us".into(),
        desktop: true,
        ..Default::default()
    };
    let select = |pod: &_, target, light| {
        batch_selection(
            r#"s1.current.catalog:[{"id":"koru","label":"Koru"}]"#,
            std::slice::from_ref(pod),
            target,
            light,
            MoveModes::Both,
        )
    };
    assert_eq!(select(&pod, id, false), Ok("s1.current".into()));
    assert!(select(&pod, Uuid::new_v4(), false).is_err());
    pod.desktop = false;
    assert!(select(&pod, id, false).is_err());
    assert_eq!(select(&pod, id, true), Ok("s1.current.light".into()));
    pod.status = "full".into();
    assert!(select(&pod, id, true).is_err());
}

#[test]
fn pod_choice_binds_the_visible_identity_without_granting_tools() {
    use koru_ui::confirm::Outcome;
    use winit::keyboard::{Key, NamedKey};
    let item = |n: u128| koru_agent_wire::BotPod {
        bots: Vec::new(),
        id: Uuid::from_u128(n).to_string(),
        name: format!("Test {n}"),
        status: "online".into(),
        region: "us".into(),
        desktop: n != 2,
        ..Default::default()
    };
    let offer = r#"s1.test.catalog:[{"id":"koru","label":"Koru"}]"#;
    let modes = MoveModes::Both;
    let dialog = || review_move("Dos", offer, modes, Some(("Offline", "owner@example.com")));
    assert!(destinations(dialog(), vec![], modes).is_err());
    assert!(destinations(dialog(), vec![item(2), item(2)], modes).is_err());
    let (single, ids) = destinations(dialog(), vec![item(1)], modes).unwrap();
    let offline = |n| koru_agent_wire::BotPod {
        status: "offline".into(),
        desktop: false,
        ..item(n)
    };
    let (held, _) = destinations(dialog(), vec![offline(1)], modes).unwrap();
    assert!(held.description().contains("Offline"));
    assert!(!held.confirm_enabled() && held.review_destination().is_none());
    let mut page: Vec<_> = (1..=6).map(offline).collect();
    page.push(item(7));
    let (mut paged, page_ids) = destinations(dialog(), page, modes).unwrap();
    assert!(paged.activate_option(3));
    assert!(!paged.activate_option(0) && !paged.confirm_enabled());
    assert!(paged.activate_option(6));
    assert_eq!(paged.picker_page(), Some(1));
    assert!(paged.activate_option(1) && paged.confirm_enabled());
    assert_eq!(
        page_ids[paged.review_destination().unwrap()],
        Uuid::from_u128(7)
    );
    let desktop = MoveModes::Desktop;
    let desktop_dialog = || {
        review_move(
            "Dos",
            offer,
            desktop,
            Some(("Offline", "owner@example.com")),
        )
    };
    let (mut full, _) = destinations(desktop_dialog(), vec![item(2)], desktop).unwrap();
    assert!(full.description().contains("Desktop full"));
    assert!(!full.confirm_enabled() && full.review_destination().is_none());
    assert!(!full.activate_option(0));
    let (mut mixed, _) = destinations(desktop_dialog(), vec![item(2), item(3)], desktop).unwrap();
    assert!(mixed.activate_option(2));
    assert!(!mixed.option_enabled(0) && !mixed.activate_option(0));
    mixed.key(&Key::Named(NamedKey::Enter));
    assert_eq!(mixed.review_destination(), None);
    assert!(mixed.activate_option(1) && mixed.confirm_enabled());
    assert_eq!(mixed.review_destination(), Some(1));
    assert!(single.confirm_enabled());
    assert_eq!(
        ids[single.review_destination().unwrap()],
        Uuid::from_u128(1)
    );
    assert!(single.description().contains("Test 1"));
    let (mut d, ids) = destinations(dialog(), (1..=9).map(item).collect(), modes).unwrap();
    let mut engine = koru_draw::text::TextEngine::new();
    let viewport = (1120., 704.);
    let press = |d: &mut koru_ui::Confirm, engine: &mut koru_draw::text::TextEngine, i: usize| {
        let rect = d.option_controls(engine, viewport)[i].2;
        assert_eq!(
            d.mouse_down(engine, viewport, rect.x + 6., rect.y + 6.),
            Outcome::Keep
        );
    };
    assert!(!d.confirm_enabled());
    let confirm = d.answers(&mut engine, viewport).pop().unwrap().2;
    assert_eq!(
        d.mouse_down(&mut engine, viewport, confirm.x + 5., confirm.y + 5.),
        Outcome::Keep
    );
    press(&mut d, &mut engine, 3);
    assert_eq!(d.picker_page(), Some(0));
    let mut scene = vello::Scene::new();
    d.draw(
        &mut scene,
        vello::kurbo::Affine::IDENTITY,
        &mut engine,
        viewport,
    );
    assert_eq!(d.key(&Key::Named(NamedKey::Escape)), Outcome::Keep);
    assert_eq!(d.review_destination(), None);
    d.key(&Key::Named(NamedKey::Enter));
    d.key(&Key::Named(NamedKey::ArrowDown));
    d.key(&Key::Named(NamedKey::Enter));
    assert!(d.confirm_enabled());
    assert_eq!(ids[d.review_destination().unwrap()], Uuid::from_u128(2));
    assert!(!d.activate_option(1));
    assert_eq!(modes.choose(offer, &d, false).unwrap(), "s1.test.light");
    press(&mut d, &mut engine, 3);
    press(&mut d, &mut engine, 6);
    assert_eq!(d.picker_page(), Some(1));
    press(&mut d, &mut engine, 2);
    assert_eq!(ids[d.review_destination().unwrap()], Uuid::from_u128(8));
    assert!(d.activate_option(1));
    assert_eq!(modes.choose(offer, &d, false).unwrap(), "s1.test");
    assert!(d.description().contains("owner@example.com"));
    assert!(d.description().contains("Test 8"));
    assert_eq!(
        d.mouse_down(&mut engine, viewport, confirm.x + 5., confirm.y + 5.),
        Outcome::Confirm
    );
}

#[test]
fn signed_out_move_offers_each_browser_method_without_leaving_the_bot() {
    use crate::mainview::{MenuAction, trash::ConfirmSubject};
    use koru_agent_wire::AccountCommand;
    for index in 0..3 {
        let (mut view, _) = crate::mainview::harness::on_document();
        let bot = BotId::mint();
        view.account_state.stage = koru_agent_wire::AccountStage::SignedOut;
        let before = view.tabs().active_tab().id;
        assert!(view.choose_bot_roster_action(Some(bot), MenuAction::RouteGrokChat));
        let (dialog, ConfirmSubject::SignInForCloudMove) = view.confirm.as_mut().unwrap() else {
            panic!()
        };
        let controls = dialog.option_controls(&mut view.engine, view.viewport);
        assert_eq!(controls.len(), 3);
        assert_eq!(controls[0].2.y, controls[1].2.y);
        assert_eq!(controls[2].2.y, controls[0].2.y);
        assert_eq!(
            controls.iter().map(|c| c.0).collect::<Vec<_>>(),
            ["Google", "Apple", "Email"]
        );
        assert!(dialog.activate_option(index));
        assert!(view.settle_confirm_outcome(koru_ui::confirm::Outcome::Keep));
        assert!(view.pane_requests.iter().any(|req| matches!(
            (index, req),
            (
                0,
                koru_workspace_host::PaneRequest::AccountTracked {
                    command: AccountCommand::StartGoogle { .. },
                    ..
                }
            ) | (
                1,
                koru_workspace_host::PaneRequest::AccountTracked {
                    command: AccountCommand::StartApple { .. },
                    ..
                }
            ) | (
                2,
                koru_workspace_host::PaneRequest::AccountTracked {
                    command: AccountCommand::StartEmailBrowser { .. },
                    ..
                }
            )
        )));
        assert_eq!(view.tabs().active_tab().id, before);
        assert!(view.bot_roster_action.is_none());
        assert!(view.cloud_check.is_none() && view.cloud_watch.moves.is_empty());
    }
}

#[test]
fn cloud_review_keeps_identity_and_mode_out_of_the_tool_grant() {
    let offer = r#"s1.test.catalog:[{"id":"koru","label":"Koru"},{"id":"","label":"Unavailable"}]"#;
    let modes = MoveModes::Both;
    let mut dialog = review_move(
        "Claudio",
        offer,
        modes,
        Some(("Offline", "owner@example.com")),
    );
    let mut engine = koru_draw::text::TextEngine::new();
    let viewport = (1120., 704.);
    assert!(dialog.description().contains("Offline"));
    assert!(dialog.description().contains("owner@example.com"));
    assert!(dialog.description().contains("Destination Pod"));
    assert_eq!(dialog.default_action(), None);
    let controls = dialog.option_controls(&mut engine, viewport);
    assert_eq!(controls.len(), 3);
    assert_eq!(controls[1].1, Some(true));
    let light = controls[0].2;
    assert_eq!(modes.choose(offer, &dialog, false).unwrap(), "s1.test");
    dialog.mouse_down(&mut engine, viewport, light.x + 5., light.y + 5.);
    assert_eq!(
        modes.choose(offer, &dialog, false).unwrap(),
        "s1.test.light"
    );
    assert!(!dialog.activate_option(3));
    assert!(dialog.activate_option(2));
    assert!(dialog.activate_option(3));
    assert!(!dialog.activate_option(6));
    assert!(dialog.activate_option(2));
    assert_eq!(
        modes.choose(offer, &dialog, false).unwrap(),
        "s1.test.light.tools-koru"
    );
    assert!(dialog.activate_option(1));
    assert_eq!(
        modes.choose(offer, &dialog, false).unwrap(),
        "s1.test.tools-koru"
    );
    let light = review_move(
        "Claudio",
        offer,
        MoveModes::Light,
        Some(("Offline", "owner@example.com")),
    );
    assert_eq!(
        MoveModes::Light.choose(offer, &light, false).unwrap(),
        "s1.test.light"
    );
}

#[test]
fn cloud_review_tools_fit_above_the_commit_button() {
    let entries = (0..9)
        .map(|i| format!(r#"{{"id":"x{i:032x}","label":"Tool {i}"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let mut dialog = review_move(
        "Claudio",
        &format!("s1.test.catalog:[{entries}]"),
        MoveModes::Both,
        Some(("Offline", "owner@example.com")),
    );
    let mut engine = koru_draw::text::TextEngine::new();
    assert!(dialog.activate_option(2));
    let viewport = (1120., 704.);
    let controls = dialog.option_controls(&mut engine, viewport);
    let last = controls.last().unwrap().2;
    let button = dialog.answers(&mut engine, viewport)[0].2;
    let mut scene = vello::Scene::new();
    dialog.draw(
        &mut scene,
        vello::kurbo::Affine::IDENTITY,
        &mut engine,
        viewport,
    );
    assert!(last.y + last.h + 60. <= button.y, "{last:?} {button:?}");
    assert!(dialog.activate_option(6));
    assert_eq!(dialog.option_page(), 1);
    assert!(dialog.activate_option(7));
    assert_eq!(dialog.selected_options().collect::<Vec<_>>(), [3]);
}

#[test]
fn cloud_review_never_shows_another_sync_accounts_email() {
    let (mut view, _) = crate::mainview::harness::on_document();
    view.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
    view.account_state.active_account_id = Some("account".into());
    view.account_state.active_scope = 7;
    view.note_move_identity(9, "other@example.com");
    assert_eq!(view.sync_email(), None);
    view.note_move_identity(7, "owner@example.com");
    assert_eq!(view.sync_email(), Some("owner@example.com"));
    view.account_state.active_account_id = Some("unrelated".into());
    assert_eq!(view.sync_email(), None);
}

#[test]
fn cloud_move_cannot_cross_accounts_between_confirmation_and_launch() {
    let (mut view, _) = crate::mainview::harness::on_document();
    view.cloud_watch.billing = None; // Exercise the hosted placement guard.
    let (bot, _, _) = fixture();
    let selector = format!(
        "s1.{}.{}{}.grok.64656661756c74.{}.0.0",
        bot.main_chat.as_uuid().simple(),
        request(&bot).unwrap().split('.').nth(1).unwrap(),
        Uuid::new_v4().simple(),
        "f".repeat(64)
    );
    view.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
    view.account_state.active_account_id = Some("first".into());
    assert!(
        view.authorize_cloud_move(bot.id.as_uuid(), crate::mainview::MenuAction::RouteGrokChat)
    );
    view.account_state.active_account_id = Some("second".into());
    view.start_check(Ok(selector), Some((1, Box::new(bot))), false, None);
    assert!(view.cloud_check.is_none() && view.cloud_watch.moves.is_empty());
}

#[test]
fn shared_cloud_signin_rechecks_the_approved_bot_after_switching_tabs() {
    use crate::mainview::cloud_setup::{Progress, SharedMove, Stage};
    let (mut view, _workspace) = crate::mainview::harness::on_document();
    view.cloud_watch.billing = None; // Resume a hosted sign-in fixture.
    let (mut bot, _, _) = fixture();
    let (_, profile, _, Some(workspace)) = view.pane_context.as_ref().unwrap() else {
        panic!()
    };
    bot.home_workspace = WorkspaceId::from_uuid(workspace.as_uuid());
    let profile = profile.as_uuid();
    let id = bot.id.as_uuid();
    view.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
    view.account_state.active_account_id = Some("original".into());
    assert!(view.authorize_cloud_move(id, crate::mainview::MenuAction::RouteGrokChat));
    assert!(view.open_bot_tab(bot.clone().into()));
    let tab = view.tabs().active_tab().id;
    let original = view.asking_bot_tab_mut(tab, bot.id).unwrap();
    original.know_bot_for_test(bot.clone());
    original.hidden();
    let other = crate::bots::tests::bot(BotId::mint(), bot.home_workspace, "Second", false);
    assert!(view.open_bot_tab(other.into()));
    let second = view.tabs().active_tab().id;
    assert_ne!(tab, second);
    let selector = format!(
        "s1.{}.{}{}.grok.64656661756c74.{}.0.0",
        bot.main_chat.as_uuid().simple(),
        request(&bot).unwrap().split('.').nth(1).unwrap(),
        profile.simple(),
        "f".repeat(64)
    );
    let (tx, receiver) = mpsc::channel();
    view.cloud_watch.moves.insert(
        id,
        SharedMove {
            approved: Box::new(bot),
            receiver,
            stage: Stage::SigningIn,
            signin: None,
            tab,
            selector: selector.clone(),
        },
    );
    tx.send(Progress::Stage(Stage::SignedIn)).unwrap();
    assert!(view.maintain_cloud_check());
    let Some(Check::Grok(pending)) = &mut view.cloud_check else {
        panic!("expected revalidation")
    };
    let (send, result) = mpsc::sync_channel(1);
    pending.result = result;
    send.send(Ok((selector.replacen("s1.", "m1.", 1), Vec::new())))
        .unwrap();
    assert!(view.finish_grok_move());
    assert_eq!(view.cloud_watch.moves[&id].selector, selector);
    assert_eq!(view.tabs().active_tab().id, second);
}

#[test]
fn cancel_or_missing_tab_cannot_launch_the_reply_test() {
    let mut view = MainView::new();
    for yes in [false, true] {
        view.confirm = Some((
            koru_ui::Confirm::asking("Test?", "One prompt", "Send once", "Cancel"),
            crate::mainview::trash::ConfirmSubject::SendGrokTest {
                destinations: Vec::new(),
                tab: u64::MAX,
                bot: BotId::mint(),
                profile: Uuid::new_v4(),
                selection: "stale".into(),
                modes: MoveModes::Desktop,
            },
        ));
        assert!(view.settle_confirm(yes));
        assert!(view.confirm.is_none() && view.cloud_check.is_none());
        assert!(!view.settle_confirm(true));
    }
}

fn fixture() -> (Bot, Uuid, thread::Snapshot) {
    let mut bot = crate::bots::tests::bot(BotId::mint(), WorkspaceId::new(), "secret-name", false);
    bot.config.model.provider = AiProviderId::parse("agent-grok").unwrap();
    let profile = ProfileId::new();
    let mut current_model = bot.config.model.clone();
    current_model.requested_model = "default".into();
    let conversation = BotConversation {
        activity: None,
        label: BotChatLabel {
            bot_id: bot.id,
            bot_name: bot.config.name.clone(),
            purpose: BotChatPurpose::Main,
        },
        chat: Chat {
            id: bot.main_chat,
            title: "private title".into(),
            private: true,
            current_model,
            branched_from: None,
            agent_working_folder: Some("private path".into()),
            agent_mode: None,
            agent_fast: None,
            pinned_at: None,
            profile_id: Some(profile),
            bot: None,
            created_at: Timestamp::from_millis(1),
            updated_at: Timestamp::from_millis(2),
        },
    };
    (
        bot,
        profile.as_uuid(),
        thread::Snapshot {
            send_workspace: None,
            room: None,
            conversation,
            revision: 1,
            settings_revision: 2,
            paused: false,
            team_paused: false,
            waiting_messages: 0,
            head_sequence: 2,
            turns: vec![],
            joined: true,
            participants: vec![],
            origin: None,
            context_usage: None,
        },
    )
}

#[test]
fn move_never_adds_an_integration_without_consent_or_silently_drops_one() {
    let offered = r#"m1.test.catalog:[{"id":"koru","label":"Cloud"},{"id":"xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","label":"Desktop"},{"id":"","label":"Unavailable"}]"#;
    let mut dialog = move_dialog("Bot", offered, MoveModes::Desktop);
    assert!(dialog.body().contains("Cloud Desktop"));
    assert!(
        move_dialog("Bot", offered, MoveModes::LocalVm)
            .body()
            .contains("on this PC using WSL")
    );
    assert_eq!(select_tools(offered, &dialog), "m1.test");
    assert!(matches_consent("m1.test", offered));
    dialog.activate_option(0);
    assert_eq!(
        select_tools(offered, &dialog),
        "m1.test.tools-koru-xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert!(!dialog.activate_option(4));
    dialog.activate_option(2);
    let subset = select_tools(offered, &dialog);
    assert_eq!(subset, "m1.test.tools-xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert!(matches_consent(&subset, offered));
    assert!(!matches_consent(&subset, &offered.replace("xaaa", "xbbc")));
    assert!(!matches_consent(
        &subset,
        &offered.replace("m1.test", "m1.other")
    ));
    assert!(!matches_consent("m1.test.tools-", offered));
    assert!(!matches_consent(
        &subset,
        &offered.replace("koru", "invalid-arg")
    ));
    dialog.activate_option(1);
    assert_eq!(select_tools(offered, &dialog), "m1.test");
    assert!(
        !move_dialog("Bot", "m1.test", MoveModes::Desktop)
            .body()
            .contains("Treg")
    );
}

#[test]
fn agent37_keeps_the_selection_through_revalidation_and_sign_in() {
    let original = r#"m1.test.catalog:[{"id":"koru","label":"Cloud"}]"#;
    let hosted = original.replacen("m1.", "a1.", 1);
    let shared = original.replacen("m1.", "s1.", 1);
    let modes = MoveModes::for_route(&shared, false, true, false);
    assert_eq!(modes, MoveModes::Both);
    let mut shared_dialog = move_dialog("Tres", &shared, modes);
    assert!(!shared_dialog.body().contains("Agent37") && !shared_dialog.body().contains("WSL"));
    let mut engine = koru_draw::text::TextEngine::new();
    let buttons = |d: &koru_ui::Confirm, e: &mut koru_draw::text::TextEngine| {
        d.answers(e, (1000., 800.))
            .into_iter()
            .map(|(_, label, _)| label)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        buttons(&shared_dialog, &mut engine),
        ["Cancel", "Cloud Light", "Cloud Desktop"]
    );
    assert_eq!(shared_dialog.default_action(), None);
    shared_dialog.activate_option(0);
    let shared_move = modes.choose(&shared, &shared_dialog, false).unwrap();
    assert_eq!(shared_move, "s1.test.tools-koru");
    let light = modes.choose(&shared, &shared_dialog, true).unwrap();
    assert_eq!(light, "s1.test.light.tools-koru");
    assert!(matches_consent(&light, original));
    assert!(!matches_consent(&light, "m1.test"));
    assert!(!matches_consent("a1.test.light.tools-koru", original));
    assert!(matches_consent(&shared_move, original));
    assert!(!matches_consent(&shared_move, &hosted));
    let full = MoveModes::for_route(&shared, false, true, true);
    let mut light_only = move_dialog("Tres", &shared, full);
    light_only.activate_option(0);
    assert_eq!(buttons(&light_only, &mut engine), ["Cancel", "Cloud Light"]);
    assert_eq!(full.choose(&shared, &light_only, false), Some(light));
    assert_eq!(full.choose(&shared, &light_only, true), None);
    let mut dialog = move_dialog("Tres", &hosted, MoveModes::Desktop);
    assert_eq!(buttons(&dialog, &mut engine), ["Cancel", "Cloud Desktop"]);
    assert!(dialog.default_action().is_none());
    dialog.activate_option(0);
    let chosen = select_tools(&hosted, &dialog);
    assert_eq!(chosen, "a1.test.tools-koru");
    assert_eq!(select_tools(original, &dialog), "m1.test.tools-koru");
    assert!(matches_consent(&chosen, original));
    assert!(!matches_consent(&chosen, "m1.test"));
    assert!(!matches_consent(
        &chosen,
        &original.replace("test", "changed")
    ));
    assert_eq!(dialog.title(), "Move Tres to the cloud?");
    assert_eq!(
        MoveModes::for_route(original, false, true, false),
        MoveModes::LocalVm
    );
}

#[test]
fn move_binds_the_main_chats_actual_provider() {
    let (mut bot, profile, mut snapshot) = fixture();
    for provider in ["agent-claude", "agent-codex", "agent-grok"] {
        bot.config.model.provider = AiProviderId::parse(provider).unwrap();
        assert!(selector(&bot, profile, &snapshot, 0).is_err());
        snapshot.conversation.chat.current_model.provider = bot.config.model.provider.clone();
        let request = route_request(&bot, &selector(&bot, profile, &snapshot, 0).unwrap()).unwrap();
        assert_eq!(request.split('.').nth(3), provider.strip_prefix("agent-"));
    }
}

#[test]
fn prepare_uses_the_effective_main_model_and_sends_no_free_text() {
    let (bot, profile, mut s) = fixture();
    let before = selector(&bot, profile, &s, 0).unwrap();
    assert!(
        before.starts_with("g1.")
            && before.contains(".grok.64656661756c74.")
            && before.ends_with(".2.0")
    );
    assert!(
        !before.contains("private") && !before.contains("secret") && !before.contains("fixture")
    );
    s.settings_revision += 1;
    assert_ne!(before, selector(&bot, profile, &s, 0).unwrap());
    s.conversation.chat.current_model.requested_model = "grok-4.7".into();
    assert!(
        selector(&bot, profile, &s, 1)
            .unwrap()
            .contains(".grok.67726f6b2d342e37.")
    );
}

#[test]
fn route_binds_the_main_chat_and_requires_shared_hosting_for_routines() {
    let (bot, profile, s) = fixture();
    let scoped = selector(&bot, profile, &s, 0).unwrap();
    let route = route_request(&bot, &scoped).unwrap();
    assert!(route.starts_with(&format!("m1.{}.", bot.main_chat.as_uuid().simple())));
    assert!(route.ends_with(".2.0") && !route.contains("secret"));
    let shared = route_request(&bot, &selector(&bot, profile, &s, 1).unwrap()).unwrap();
    assert!(shared.starts_with("s1.") && shared.ends_with(".2.0"));
    assert!(matches_consent(&format!("{shared}.light"), &shared));
    assert!(!matches_consent(&shared.replacen("s1.", "m1.", 1), &shared));
    assert!(!matches_consent(&shared, &route));
}

#[test]
fn refuse_unrelated_or_busy_conversations() {
    let (bot, profile, mut s) = fixture();
    assert!(selector(&bot, Uuid::new_v4(), &s, 0).is_err());
    assert!(selector(&bot, profile, &s, 17).is_err());
    s.waiting_messages = 1;
    assert!(selector(&bot, profile, &s, 0).is_err());
    s.waiting_messages = 0;
    s.conversation.label.bot_id = BotId::mint();
    assert!(selector(&bot, profile, &s, 0).is_err());
    s.conversation.label.bot_id = bot.id;
    s.conversation.chat.current_model.provider = AiProviderId::parse("agent-codex").unwrap();
    assert!(selector(&bot, profile, &s, 0).is_err());
}

#[test]
fn destinations_show_real_capacity_disable_desktop_when_full_and_offer_add_pod() {
    use koru_ui::confirm::Outcome;
    let offer = r#"s1.test.catalog:[{"id":"koru","label":"Koru"}]"#;
    let modes = MoveModes::Both;
    let dialog = || review_move("Claudio", offer, modes, Some(("Work", "owner@example.com")));
    let mut engine = koru_draw::text::TextEngine::new();
    let viewport = (1120., 704.);

    // 1. Extended capacity pod with Desktop slots full keeps Light selectable and disables Desktop.
    let desktop_full_pod = koru_agent_wire::BotPod {
        id: Uuid::from_u128(1).to_string(),
        name: "Pod A".into(),
        status: "online".into(),
        region: "us".into(),
        desktop: true,
        bots: Vec::new(),
        hosted_count: Some(5),
        hosted_limit: Some(30),
        active_limit: Some(3),
        active_now: Some(1),
        queued_now: Some(0),
        desktop_count: Some(1),
        desktop_limit: Some(1),
        disk_gb: Some(20),
        disk_free_mb: Some(3584),
    };
    let (mut d, _) = destinations(dialog(), vec![desktop_full_pod], modes).unwrap();
    let desc = d.description();
    assert!(desc.contains("5 of 30 bots"), "desc={desc}");
    assert!(desc.contains("3 active at once"), "desc={desc}");
    assert!(desc.contains("3.5 GB free"), "desc={desc}");
    assert!(
        desc.contains("Pod A’s browser slots are full"),
        "desc={desc}"
    );
    assert!(d.confirm_enabled());
    assert_eq!(d.review_choice(), Some(0)); // Light selected
    assert!(d.option_enabled(0));
    assert!(!d.option_enabled(1)); // Desktop disabled
    assert!(!d.activate_option(1));
    assert_eq!(modes.choose(offer, &d, false).unwrap(), "s1.test.light");

    // Disabled Desktop card exposes an inline "Upgrade Pod" action that returns Outcome::Alternative.
    let upgrade_rect = d
        .disabled_choice_action_rect(&mut engine, viewport)
        .expect("Upgrade Pod action on disabled Desktop card");
    let (ux, uy) = upgrade_rect.centre();
    assert_eq!(
        d.mouse_down(&mut engine, viewport, ux, uy),
        Outcome::Alternative
    );

    // Clicking the dropdown opens "+ Add another Pod" which returns Outcome::Alternative.
    let controls = d.option_controls(&mut engine, viewport);
    let picker_rect = controls.last().unwrap().2;
    assert_eq!(
        d.mouse_down(
            &mut engine,
            viewport,
            picker_rect.x + 8.,
            picker_rect.y + 8.
        ),
        Outcome::Keep
    );
    let rows = d.option_controls(&mut engine, viewport);
    assert_eq!(rows.last().unwrap().0, "+ Add another Pod");
    let add_rect = rows.last().unwrap().2;
    assert_eq!(
        d.mouse_down(&mut engine, viewport, add_rect.x + 8., add_rect.y + 8.),
        Outcome::Alternative
    );

    // 2. When all Pods are full (hosted_count >= hosted_limit), confirm is disabled and "+ Add Pod" alternative is shown.
    let full_pod = koru_agent_wire::BotPod {
        id: Uuid::from_u128(2).to_string(),
        name: "Pod Full".into(),
        status: "online".into(),
        region: "eu".into(),
        desktop: true,
        bots: Vec::new(),
        hosted_count: Some(30),
        hosted_limit: Some(30),
        active_limit: Some(3),
        active_now: Some(2),
        queued_now: Some(0),
        desktop_count: Some(1),
        desktop_limit: Some(1),
        disk_gb: Some(20),
        disk_free_mb: Some(1200),
    };
    let (d_full, _) = destinations(dialog(), vec![full_pod], modes).unwrap();
    assert!(!d_full.confirm_enabled());
    assert!(
        d_full
            .description()
            .contains("Not enough capacity on Pod Full")
    );
    assert!(d_full.description().contains("30 of 30 bots"));
    assert!(
        d_full
            .answers(&mut engine, viewport)
            .iter()
            .any(|(o, label, _)| *o == Outcome::Alternative && label == "+ Add Pod")
    );

    // 3. When a Pod is blocked by low disk (< 512 MiB) despite open bot slots, show low-disk copy instead of bot-count full copy.
    let low_disk_pod = koru_agent_wire::BotPod {
        id: Uuid::from_u128(3).to_string(),
        name: "Pod Disk".into(),
        status: "online".into(),
        region: "us".into(),
        desktop: true,
        bots: Vec::new(),
        hosted_count: Some(5),
        hosted_limit: Some(30),
        active_limit: Some(3),
        active_now: Some(0),
        queued_now: Some(0),
        desktop_count: Some(0),
        desktop_limit: Some(1),
        disk_gb: Some(20),
        disk_free_mb: Some(307),
    };
    let (d_disk, _) = destinations(dialog(), vec![low_disk_pod], modes).unwrap();
    let disk_desc = d_disk.description();
    assert!(!d_disk.confirm_enabled());
    assert!(
        disk_desc.contains("Low disk space on Pod Disk"),
        "disk_desc={disk_desc}"
    );
    assert!(
        disk_desc.contains("Pod Disk only has 0.2 GB free"),
        "disk_desc={disk_desc}"
    );
    assert!(!disk_desc.contains("is hosting 5 of 30 bots"));
}

#[test]
fn upgrade_pod_inline_action_closes_confirm_and_opens_pod_plans_website() {
    use koru_ui::confirm::Outcome;
    use koru_workspace_host::{PaneRequest, View};

    let (mut view, _) = crate::mainview::harness::on_document();
    view.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
    view.account_state.active_scope = 7;
    view.account_state.active_account_id = Some(Uuid::new_v4().to_string());
    while view.take_pane_request().is_some() {}

    let (bot, profile, _) = fixture();
    let modes = MoveModes::Both;
    let offer = "s1.test";
    let dialog = review_move(
        "Codex",
        offer,
        modes,
        Some(("Personal", "owner@example.com")),
    );
    let desktop_full_pod = koru_agent_wire::BotPod {
        id: Uuid::from_u128(1).to_string(),
        name: "Koru Pod".into(),
        status: "online".into(),
        region: "us".into(),
        desktop: false,
        bots: Vec::new(),
        hosted_count: Some(0),
        hosted_limit: Some(12),
        active_limit: Some(2),
        active_now: Some(0),
        queued_now: Some(0),
        desktop_count: Some(0),
        desktop_limit: Some(0),
        disk_gb: Some(4),
        disk_free_mb: Some(3600),
    };
    let (dialog, ids) = destinations(dialog, vec![desktop_full_pod], modes).unwrap();
    let viewport = (1280.0, 800.0);
    let upgrade_rect = dialog
        .disabled_choice_action_rect(&mut view.engine, viewport)
        .expect("Upgrade Pod action on disabled Desktop card");
    let (ux, uy) = upgrade_rect.centre();

    view.confirm = Some((
        dialog,
        crate::mainview::trash::ConfirmSubject::SendGrokTest {
            destinations: ids,
            tab: 1,
            bot: bot.id,
            profile,
            selection: offer.into(),
            modes,
        },
    ));

    let out = view
        .confirm
        .as_mut()
        .unwrap()
        .0
        .mouse_down(&mut view.engine, viewport, ux, uy);
    assert_eq!(out, Outcome::Alternative);
    assert!(view.settle_confirm_outcome(out));
    assert!(view.confirm.is_none());
    assert!(view.toast.is_none());

    let opened = std::iter::from_fn(|| view.take_pane_request()).find(|r| {
        matches!(
            r,
            PaneRequest::OpenWebsite(url) if url.contains("/en/dashboard/cloud-bots/start?back=")
        )
    });
    assert!(
        opened.is_some(),
        "expected Upgrade Pod to open /en/dashboard/cloud-bots/start?back= via OpenWebsite"
    );
}
