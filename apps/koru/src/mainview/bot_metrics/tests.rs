// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::mainview::harness::container;

#[test]
fn routine_navigation_reuses_only_the_expected_bot_and_preserves_main() {
    let (mut v, _w) = container();
    let bot = crate::bots::roster::RosterBot::from(crate::bots::tests::bot(
        koru_ai_core::bots::BotId::mint(),
        koru_store_core::ids::WorkspaceId::from_uuid(v.current_workspace().unwrap().as_uuid()),
        "Scout",
        false,
    ));
    let chat = koru_ai_core::ChatId::new();
    assert!(v.open_metrics(MetricsScope::Workspace));
    assert!(v.open_metrics_routine(bot.clone(), chat));
    let first = v.tabs().active_tab().id;
    assert_eq!(v.tabs().active_tab().view.chat_id(), Some(chat));
    assert!(v.open_bot_tab(bot.clone()));
    let count = v.tabs().len();
    assert!(v.open_metrics(MetricsScope::Workspace));
    let mut other = bot.clone();
    other.id = koru_ai_core::bots::BotId::mint();
    assert!(!v.open_metrics_routine(other, chat));
    assert!(v.open_metrics_routine(bot.clone(), chat));
    assert_eq!(v.tabs().active_tab().id, first);
    assert_eq!(v.tabs().len(), count);
    assert!(
        v.tabs()
            .iter()
            .any(|tab| tab.view.chat_id() == Some(bot.main_chat))
    );
}
