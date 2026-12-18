// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::mainview::MenuAction;
use koru_ai_core::bots::BotId;

#[test]
fn link_is_ephemeral_and_url_contains_no_account_or_bearer() {
    let owner = (3, uuid::Uuid::new_v4().to_string());
    let link = Link::new(owner.clone());
    let url = link.url();
    assert_eq!(link.checkout_url(false), format!("{url}&plan=light"));
    assert_eq!(link.checkout_url(true), format!("{url}&plan=desktop"));
    assert!(!url.contains(&link.token) && !url.contains(&owner.1));
    assert_ne!(url, Link::new(owner).url());
    assert_eq!(
        hash("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn light_can_review_upgrade_but_cannot_start_desktop() {
    assert_eq!(Prompt::Check.action(true), Some(Action::Pair));
    assert_eq!(Prompt::Retry.action(true), Some(Action::Pair));
    assert_eq!(Prompt::Light.action(false), Some(Action::Light));
    assert_eq!(Prompt::Light.action(true), Some(Action::Dashboard));
    assert_eq!(Prompt::Desktop.action(true), Some(Action::Light));
    assert_eq!(Prompt::Desktop.action(false), Some(Action::Desktop));
    for (state, prompt) in [
        ("available", Prompt::Choose),
        ("preparing", Prompt::Preparing),
        ("light", Prompt::Light),
        ("desktop", Prompt::Desktop),
        ("checkout", Prompt::Attention),
        ("unlinked", Prompt::Connect),
        ("verified", Prompt::Retry),
    ] {
        assert_eq!(
            decode(
                Action::Status,
                Reply {
                    sandbox: true,
                    state: state.into()
                }
            ),
            Outcome::Ask(prompt)
        );
    }
    assert_eq!(
        decode(
            Action::Desktop,
            Reply {
                sandbox: false,
                state: "verified".into()
            }
        ),
        Outcome::Ask(Prompt::Retry)
    );
}

#[test]
fn test_move_requires_signin_and_discards_results_on_account_switch() {
    let (mut view, _) = crate::mainview::harness::on_document();
    view.cloud_watch.billing = Some(Sandbox::default());
    let bot = BotId::mint();
    view.account_state.stage = koru_agent_wire::AccountStage::SignedOut;
    assert!(view.choose_bot_roster_action(Some(bot), MenuAction::RouteGrokChat));
    assert!(matches!(
        view.confirm,
        Some((_, ConfirmSubject::SignInForCloudMove))
    ));
    assert!(view.settle_confirm(false));
    view.account_state.stage = koru_agent_wire::AccountStage::SignedIn;
    view.account_state.active_account_id = Some(uuid::Uuid::new_v4().to_string());
    assert!(view.choose_bot_roster_action(Some(bot), MenuAction::RouteGrokChat));
    assert!(matches!(
        view.confirm,
        Some((_, ConfirmSubject::TestBotPlan(Prompt::Connect)))
    ));
    assert!(view.settle_confirm(false));
    assert!(view.begin_plan_test());
    let Some(Check::Billing(check)) = &mut view.cloud_check else {
        panic!()
    };
    let (tx, rx) = mpsc::channel();
    check.result = rx;
    tx.send(Outcome::Ask(Prompt::Desktop)).unwrap();
    view.account_state.active_account_id = Some(uuid::Uuid::new_v4().to_string());
    assert!(view.maintain_cloud_check());
    assert!(
        view.confirm.is_none() && view.cloud_check.is_none() && view.cloud_watch.moves.is_empty()
    );
    assert!(view.bot_roster_action.is_none());
}
