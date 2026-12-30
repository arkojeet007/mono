// SPDX-License-Identifier: MPL-2.0

//! **The setup card's frame**, laid out in memory: its width beside the
//! welcome sidebar, its fit at the smallest windows in every language, its
//! targets, its square profile and workspace tiles with hover pencil
//! affordances, and its place in the inspector. Nothing here opens a window,
//! touches a disk or reaches a Store.

use super::*;

#[test]
fn workspace_setup_opens_profile_and_workspace_directly_with_sign_in_link() {
    for (width, height) in [(720.0, 640.0), (1000.0, 680.0), (1440.0, 900.0)] {
        let mut view = view(width, height);
        view.set_custom_caption(true);
        view.show_workspace_setup();
        assert_eq!(view.screen, Screen::Setup);
        assert!(!view.connect_account);
        let (_, setup_frame) = view.setup_frame();
        let card = rect(&setup_frame, KEY_CARD);
        let area = view.setup_area();
        assert!((card.x + card.w * 0.5 - width * 0.5).abs() < 0.01);
        assert!((card.y + card.h * 0.5 - (area.y + area.h * 0.5)).abs() < 0.01);
        assert!(
            card.h < super::super::welcome_modal::tokens::WELCOME_MODAL_MIN_H.value,
            "standalone setup card sizes naturally without pricing-modal padding: h={}",
            card.h
        );
        assert!(setup_frame.node(KEY_BACK).is_none());
        assert!(setup_frame.node(KEY_SIGN_IN).is_some());
        assert!(view.controls().contains(&Hit::WelcomeExisting));
        assert!(!view.controls().contains(&Hit::Back));
        let records = capture(&mut view);
        assert!(!records.iter().any(|r| r.name == "WelcomeSidebar"));

        // Clicking "Sign in" opens browser sign-in without a "Change" plan link.
        let sign_in_center = rect(&setup_frame, KEY_SIGN_IN).centre();
        assert_eq!(
            view.hit(sign_in_center.0, sign_in_center.1),
            Some(Hit::WelcomeExisting)
        );
        assert!(view.mouse_down(sign_in_center.0, sign_in_center.1));
        assert_eq!(view.screen, Screen::Browser);
        assert_eq!(view.take_action(), Some(Action::StartEmailBrowser));
        let (_, browser_frame) = view.browser_modal_frame();
        assert!(
            browser_frame
                .node(super::super::browser_modal::KEY_CHANGE_PLAN)
                .is_none()
        );
        assert!(!view.controls().contains(&Hit::ChangePlan));

        // Cancelling or continuing offline returns directly to Setup, never Entry.
        view.activate(Hit::BrowserOffline);
        assert_eq!(view.screen, Screen::Setup);
        assert!(!view.connect_account);

        view.activate(Hit::WelcomeExisting);
        let _ = view.take_action();
        view.account_cancelled();
        assert_eq!(view.screen, Screen::Setup);
        assert!(!view.connect_account);

        // Creating a local profile works directly from first launch.
        view.owner_name
            .borrow_mut()
            .set_text(&mut view.engine, "Mara");
        view.activate(Hit::Primary);
        assert!(matches!(
            view.pending,
            Some(super::super::Action::CreateLocalProfile {
                connect_account: false,
                ..
            })
        ));
    }
}

#[test]
fn workspace_setup_modal_fits_minimum_window_in_every_language() {
    for lang in koru_i18n::Lang::ALL {
        for (width, height) in [(452.0, 640.0), (1000.0, 680.0)] {
            let mut view = OnboardingView::default();
            view.language = lang;
            view.set_viewport(width, height);
            view.set_custom_caption(true);
            view.show_workspace_setup();
            assert_eq!(view.screen, Screen::Setup);
            let area = view.setup_area();
            let (_, frame) = view.setup_frame();
            for node in &frame.nodes {
                assert!(
                    !node.overflow,
                    "{lang:?} {width}x{height}: {} overflows",
                    node.name
                );
            }
            let card = rect(&frame, KEY_CARD);
            assert!(
                card.x >= area.x - 0.5 && card.x + card.w <= area.x + area.w + 0.5,
                "{lang:?} horizontal overflow: card={card:?} area={area:?}"
            );
            assert!(
                card.y >= area.y - 0.5 && card.y + card.h <= area.y + area.h + 0.5,
                "{lang:?} vertical overflow: card={card:?} area={area:?}"
            );
            let sign_in = rect(&frame, KEY_SIGN_IN);
            assert!(
                sign_in.x >= card.x
                    && sign_in.x + sign_in.w <= card.x + card.w + 0.5
                    && sign_in.y + sign_in.h <= card.y + card.h + 0.5,
                "{lang:?}: Sign in link outside card: sign_in={sign_in:?} card={card:?}"
            );
            assert!(
                frame.diagnostics.is_empty(),
                "{lang:?}: {:?}",
                frame.diagnostics
            );
        }
    }
}

#[test]
fn workspace_setup_is_centered_and_switches_between_o1_and_o2() {
    for (width, height) in [(720.0, 640.0), (1000.0, 680.0), (1440.0, 900.0)] {
        let mut view = view(width, height);
        view.set_custom_caption(true);
        view.show_workspace_welcome_pricing();
        assert_eq!(view.screen, Screen::Entry);
        let (_, welcome_frame) = view.welcome_modal_frame();
        let welcome_card = rect(&welcome_frame, super::super::welcome_modal::KEY_CARD);
        let area = view.setup_area();
        assert!((welcome_card.x + welcome_card.w * 0.5 - width * 0.5).abs() < 0.01);
        assert!((welcome_card.y + welcome_card.h * 0.5 - (area.y + area.h * 0.5)).abs() < 0.01);
        let records = capture(&mut view);
        assert!(!records.iter().any(|r| r.name == "WelcomeSidebar"));

        // Click "Sign in" to enter O2 (Finish in your browser), then click "Change" to return.
        view.activate(Hit::WelcomeExisting);
        assert_eq!(view.screen, Screen::Browser);
        assert_eq!(view.take_action(), Some(Action::StartEmailBrowser));
        let (_, browser_frame) = view.browser_modal_frame();
        let card = rect(&browser_frame, super::super::browser_modal::KEY_CARD);
        assert!((card.x + card.w * 0.5 - width * 0.5).abs() < 0.01);
        assert!((card.y + card.h * 0.5 - (area.y + area.h * 0.5)).abs() < 0.01);
        assert!(
            browser_frame
                .node(super::super::browser_modal::KEY_CHANGE_PLAN)
                .is_some()
        );
        assert!(view.controls().contains(&Hit::ChangePlan));

        view.activate(Hit::ChangePlan);
        assert_eq!(view.screen, Screen::Entry);
    }
}

#[test]
fn workspace_setup_plan_picker_transitions_to_browser_and_offline_setup() {
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    let mut view = view(1000.0, 680.0);
    view.show_workspace_welcome_pricing();
    assert_eq!(view.screen, Screen::Entry);

    let (_, f) = view.welcome_modal_frame();
    assert!(f.node(super::super::welcome_modal::KEY_FREE_CARD).is_some());
    assert!(f.node(super::super::welcome_modal::KEY_PAID_CARD).is_some());
    assert!(f.node(super::super::welcome_modal::KEY_FREE_CTA).is_some());
    assert!(f.node(super::super::welcome_modal::KEY_PAID_CTA).is_some());
    assert!(f.node(super::super::welcome_modal::KEY_TIER_0).is_some());
    assert!(f.node(super::super::welcome_modal::KEY_TIER_1).is_some());
    assert!(f.node(super::super::welcome_modal::KEY_TIER_2).is_some());

    // Tab cycles cleanly through every interactive O1 control.
    let start = view.focus;
    let controls = view.controls();
    for _ in 0..controls.len() {
        view.key(&Key::Named(NamedKey::Tab), None, ModifiersState::empty());
    }
    assert_eq!(view.focus, start);

    // Selecting "Continue offline without an account" opens Setup for Profile + Workspace.
    view.activate(Hit::ContinueOffline);
    assert_eq!(view.screen, Screen::Setup);
    assert!(!view.connect_account);
    view.owner_name
        .borrow_mut()
        .set_text(&mut view.engine, "Mara");
    view.activate(Hit::Primary);
    assert!(matches!(
        view.pending,
        Some(super::super::Action::CreateLocalProfile {
            connect_account: false,
            ..
        })
    ));
}

#[test]
fn welcome_modal_dispatches_free_paid_forest_checkout_and_o2_change() {
    let mut view = view(1000.0, 680.0);
    view.show_workspace_welcome_pricing();
    assert_eq!(view.take_telemetry(), vec![Telemetry::Shown]);

    // Choosing Free opens browser sign-in (O2) with no paid checkout queued.
    view.activate(Hit::ChooseFree);
    assert_eq!(view.screen, Screen::Browser);
    assert_eq!(view.take_action(), Some(Action::StartEmailBrowser));
    assert_eq!(view.selected_paid_checkout(), None);
    let (_, o2_frame) = view.browser_modal_frame();
    assert!(
        o2_frame
            .node(super::super::browser_modal::KEY_CHOSEN_PLAN)
            .is_some()
    );
    assert!(
        o2_frame
            .node(super::super::browser_modal::KEY_CHANGE_PLAN)
            .is_some()
    );
    assert!(
        o2_frame
            .node(super::super::browser_modal::KEY_OFFLINE)
            .is_some()
    );

    // Clicking "Change" on O2 cancels the wait and returns to O1.
    view.activate(Hit::ChangePlan);
    assert_eq!(view.screen, Screen::Entry);

    // Selecting Forest (tier 2), Yearly, and 3 TB produces ("max_yearly", Some(3)).
    view.activate(Hit::BillingYearly);
    view.activate(Hit::PlanTier(2));
    view.activate(Hit::MaxTbIncrement);
    view.activate(Hit::MaxTbIncrement);
    assert_eq!(view.welcome_max_tb, 3);
    view.activate(Hit::ChoosePaid);
    assert_eq!(view.screen, Screen::Browser);
    assert_eq!(view.take_action(), Some(Action::StartEmailBrowser));
    assert_eq!(
        view.selected_paid_checkout(),
        Some(("max_yearly".to_owned(), Some(3)))
    );

    // Advancing past 10 TB switches CTA to Contact us -> OpenExternalUrl.
    view.activate(Hit::ChangePlan);
    view.welcome_max_tb = 11;
    view.activate(Hit::ChoosePaid);
    assert_eq!(view.screen, Screen::Entry);
    assert!(matches!(
        view.take_action(),
        Some(Action::OpenExternalUrl(url)) if url.ends_with("/en/contact")
    ));

    // Checkout pending & incomplete modals carry dynamic plan + quantity.
    view.welcome_max_tb = 3;
    view.activate(Hit::ChoosePaid);
    let _ = view.take_action();
    view.show_checkout_pending();
    assert!(view.is_checkout_pending());
    view.activate(Hit::ReopenCheckout);
    assert_eq!(
        view.take_action(),
        Some(Action::StartCheckout {
            plan: "max_yearly".to_owned(),
            quantity: Some(3),
        })
    );
    view.activate(Hit::CancelCheckout);
    assert_eq!(view.screen, Screen::CheckoutIncomplete);
    assert_eq!(view.take_action(), Some(Action::CancelCheckout));
    view.activate(Hit::BillingMonthly);
    view.activate(Hit::RetryCheckout);
    assert_eq!(view.screen, Screen::CheckoutPending);
    assert_eq!(
        view.take_action(),
        Some(Action::StartCheckout {
            plan: "max".to_owned(),
            quantity: Some(3),
        })
    );

    // Signed-in account with 0 profiles opens Screen::Setup with owner name prefilled.
    view.set_account_provider("google");
    view.set_account_email("steven@example.com".into());
    view.show_account_profile_choices("Steven Liechti", Vec::new());
    assert_eq!(view.screen, Screen::Setup);
    assert!(view.connect_account);
    assert_eq!(view.owner_name.borrow().value(), "Steven Liechti");

    // Pricing URL obeys origin normalization and locale segments.
    assert_eq!(
        super::super::pricing_url_for(None, koru_i18n::Lang::En),
        "https://www.koru.do/en/pricing"
    );
    assert_eq!(
        super::super::pricing_url_for(
            Some("https://staging.koru.do/support"),
            koru_i18n::Lang::PtBr
        ),
        "https://staging.koru.do/pt/pricing"
    );
}

#[test]
fn welcome_modal_fits_minimum_window_in_every_language() {
    for lang in koru_i18n::Lang::ALL {
        for tier_index in [0usize, 1, 2] {
            let mut view = view(1000.0, 680.0);
            view.language = lang;
            view.set_custom_caption(true);
            view.show_workspace_welcome_pricing();
            view.welcome_tier_index = tier_index;
            let area = view.setup_area();
            let (_, frame) = view.welcome_modal_frame();
            let card = rect(&frame, super::super::welcome_modal::KEY_CARD);
            assert!(
                card.x >= area.x - 0.5 && card.x + card.w <= area.x + area.w + 0.5,
                "{lang:?} tier={tier_index} horizontal overflow: card={card:?} area={area:?}"
            );
            assert!(
                card.y >= area.y - 0.5 && card.y + card.h <= area.y + area.h + 0.5,
                "{lang:?} tier={tier_index} vertical overflow: card={card:?} area={area:?}"
            );
        }
    }
}

fn view(width: f32, height: f32) -> OnboardingView {
    let mut view = OnboardingView::default();
    view.set_viewport(width, height);
    view.show_setup();
    view
}

fn frame(view: &mut OnboardingView) -> Frame {
    view.setup_frame().1
}

fn rect(frame: &Frame, key: ElKey) -> Rect {
    frame
        .node(key)
        .unwrap_or_else(|| panic!("{key:?} is on the card"))
        .rect
}

fn capture(view: &mut OnboardingView) -> Vec<inspect::Record> {
    let mut canvas = Scene::new();
    let root = Affine::IDENTITY;
    let capture = inspect::Frame::begin(
        1,
        root,
        scene::rect(0.0, 0.0, view.viewport.0, view.viewport.1),
    );
    view.draw(&mut canvas, root);
    capture.finish().records
}

fn within(records: &[inspect::Record], mut at: usize, ancestor: usize) -> bool {
    while let Some(parent) = records[at].parent {
        if parent == ancestor {
            return true;
        }
        at = parent;
    }
    false
}

/// **At most 540, never wider than the area beside the sidebar less 32**
/// (D6, Q-B): 420 at the 452 minimum, 540 at 759, 408.8 at 760 where the
/// sidebar appears, 540 at the default 1000. Always wholly beside the
/// sidebar. Embedded, it takes the host's column and draws no panel.
#[test]
fn the_card_width_follows_the_area_beside_the_sidebar() {
    for (width, height, expected) in [
        (452.0, 640.0, 420.0),
        (759.0, 640.0, 540.0),
        (760.0, 640.0, 408.8),
        (1000.0, 680.0, 540.0),
    ] {
        let mut view = view(width, height);
        let frame = frame(&mut view);
        let card = rect(&frame, KEY_CARD);
        assert!(
            (card.w - expected).abs() < 0.01,
            "{width}×{height}: card {} wide, expected {expected}",
            card.w
        );
        let (_, right) = welcome::split(width, height);
        assert!(card.x >= right.x && card.x + card.w <= right.x + right.w + 0.01);
        assert!(card.y >= right.y && card.y + card.h <= right.y + right.h + 0.01);
    }

    let mut embedded = OnboardingView::default();
    embedded.set_embedded(true);
    embedded.set_owner_label(SetupOwnerLabel::Profile);
    embedded.show_setup();
    embedded.set_viewport(480.0, 900.0);
    assert!(
        !embedded.controls().contains(&Hit::Back),
        "no Back button when embedded"
    );
    assert_eq!(embedded.setup_primary_label(), "Create Profile");
    let frame = frame(&mut embedded);
    assert!(
        frame.node(KEY_BACK).is_none(),
        "Back is omitted in embedded new-profile mode"
    );
    let card = rect(&frame, KEY_CARD);
    assert_eq!((card.x, card.y), (0.0, 0.0));
    assert!(
        (card.w - 480.0).abs() < 0.01,
        "the host's column: {}",
        card.w
    );
    let records = capture(&mut embedded);
    assert!(
        !records.iter().any(|record| record.name == "FloatingPanel"),
        "no panel when embedded"
    );
}

/// **The card fits the smallest windows in every language**, the minimum and
/// the narrowest card beside the sidebar, on the local route and the
/// connected one with its note: nothing overflows, the card's bottom is in
/// the window, and the primary is whole.
#[test]
fn the_card_fits_the_minimum_window_in_every_language() {
    for lang in koru_i18n::Lang::ALL {
        for (width, height) in [(452.0, 640.0), (760.0, 640.0)] {
            for connected in [false, true] {
                let mut view = OnboardingView::default();
                view.language = lang;
                view.set_viewport(width, height);
                if connected {
                    view.begin_connected_profile_creation();
                } else {
                    view.show_setup();
                }
                let frame = frame(&mut view);
                let case = format!("{}/{width}×{height}/connected {connected}", lang.tag());
                for node in &frame.nodes {
                    assert!(!node.overflow, "{case}: {} overflows", node.name);
                }
                let card = rect(&frame, KEY_CARD);
                assert!(
                    card.y >= 0.0 && card.y + card.h <= height,
                    "{case}: {card:?}"
                );
                assert!(
                    card.x >= 0.0 && card.x + card.w <= width,
                    "{case}: {card:?}"
                );
                let primary = rect(&frame, KEY_PRIMARY);
                assert!(primary.w > 0.0 && primary.h > 0.0, "{case}");
                assert!(
                    primary.x >= card.x
                        && primary.x + primary.w <= card.x + card.w + 0.01
                        && primary.y + primary.h <= card.y + card.h + 0.01,
                    "{case}: the primary is cut off: {primary:?} in {card:?}"
                );
                assert!(
                    frame.diagnostics.is_empty(),
                    "{case}: {:?}",
                    frame.diagnostics
                );
                view.draw(&mut Scene::new(), Affine::IDENTITY);
            }
        }
    }
}

/// **Every target comes from the frame**: a press at the middle of each
/// keyed node answers the control the table maps it to, including both the
/// profile and workspace appearance tiles.
#[test]
fn every_target_comes_from_the_frame() {
    let mut view = OnboardingView::default();
    view.set_viewport(1000.0, 680.0);
    // A parked account creation offers *Resume*; a recovery list offers the
    // link; a name makes the primary pressable.
    view.account_creation_required(&AccountState::default());
    view.activate_account_action(2);
    assert_eq!(view.screen, Screen::Setup);
    view.show_recovery(
        vec![RecoverableProfile {
            profile: koru_core::ProfileId::new(),
            deletion: koru_store_core::ids::DeletionId::new(),
            name: "Work".into(),
            at_ms: 1_000,
            workspaces: 1,
            unavailable: 0,
        }],
        Vec::new(),
    );
    view.owner_name
        .borrow_mut()
        .set_text(&mut view.engine, "Ana");
    let frame = frame(&mut view);
    for (key, hit) in [
        (KEY_AVATAR, Hit::ProfileAppearance),
        (KEY_NAME, Hit::Name),
        (KEY_TILE, Hit::WorkspaceAppearance),
        (KEY_WORKSPACE_NAME, Hit::WorkspaceName),
        (KEY_PRIMARY, Hit::Primary),
        (KEY_BACK, Hit::Back),
        (KEY_RESUME, Hit::ResumeAccount),
        (KEY_RECOVERY, Hit::Recovery),
    ] {
        let (x, y) = rect(&frame, key).centre();
        assert_eq!(view.hit(x, y), Some(hit), "{key:?}");
        assert_eq!(hit_for_key(key), Some(hit));
        assert_eq!(key_for_hit(hit), Some(key));
    }
}

/// Hovering either the profile or workspace square tile marks it hovered for
/// the pencil overlay, and clicking it opens the icon-and-color modal for
/// that target.
#[test]
fn hovering_and_clicking_profile_or_workspace_tile_opens_its_appearance_modal() {
    let mut view = view(1000.0, 680.0);
    let layout = frame(&mut view);

    for (key, expected_hit, expected_component, expected_target) in [
        (
            KEY_AVATAR,
            Hit::ProfileAppearance,
            "ProfileIcon",
            koru_appearance_ui::Target::DraftProfile,
        ),
        (
            KEY_TILE,
            Hit::WorkspaceAppearance,
            "WorkspaceIcon",
            koru_appearance_ui::Target::Draft,
        ),
    ] {
        let tile = rect(&layout, key);
        assert_eq!(tile.w, tile.h, "{expected_component} is square");
        let (x, y) = tile.centre();
        assert!(view.mouse_move(x, y));
        assert_eq!(view.hover, Some(expected_hit));
        let records = capture(&mut view);
        let icon_record = records
            .iter()
            .find(|r| r.name == expected_component)
            .unwrap_or_else(|| panic!("{expected_component} is captured"));
        assert!(
            icon_record
                .properties
                .iter()
                .any(|p| p.name == "hovered" && p.value == "true"),
            "{expected_component} shows hover pencil state"
        );
        assert!(view.mouse_down(x, y));
        let panel = view
            .workspace_appearance
            .as_ref()
            .expect("clicking tile opens modal");
        assert_eq!(panel.target, expected_target);
        view.workspace_appearance = None;
    }
}

/// **One floating panel, and the card inside it** (D7): the inspector shows
/// the card's element tree under the panel, with the shared components —
/// the name fields, the square profile and workspace tiles, and the monochrome
/// primary button — and no inline color or emoji rows.
#[test]
fn the_card_tree_nests_under_one_floating_panel_in_the_inspector() {
    let mut view = view(1000.0, 680.0);
    view.owner_name
        .borrow_mut()
        .set_text(&mut view.engine, "Ana");
    let records = capture(&mut view);
    let panels: Vec<usize> = records
        .iter()
        .enumerate()
        .filter_map(|(i, r)| (r.name == "FloatingPanel").then_some(i))
        .collect();
    assert_eq!(panels.len(), 1, "one floating panel");
    let card = records
        .iter()
        .position(|r| r.name == CARD)
        .expect("the card's element");
    assert!(within(&records, card, panels[0]));
    for component in [
        "NameField",
        "Profile tile",
        "ProfileIcon",
        "Workspace tile",
        "WorkspaceIcon",
        "KoruButton",
    ] {
        let found: Vec<usize> = records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| (r.name == component).then_some(i))
            .collect();
        assert!(!found.is_empty(), "{component} is drawn");
        for index in found {
            assert!(within(&records, index, card), "{component} is in the card");
        }
    }
    for removed in ["KoruAvatar", "ColorPickerRow", "KoruSwatch", "KoruEmojiRow"] {
        assert!(
            !records.iter().any(|r| r.name == removed),
            "{removed} is no longer on the setup card"
        );
    }
    let primary = records
        .iter()
        .find(|r| {
            r.name == "KoruButton"
                && r.properties
                    .iter()
                    .any(|p| p.name == "variant" && p.value == "Inverted")
        })
        .expect("Start using Koru wears the monochrome Inverted button role");
    assert!(
        primary
            .properties
            .iter()
            .any(|p| p.name == "background token" && p.value == "theme::p().text")
    );
}
