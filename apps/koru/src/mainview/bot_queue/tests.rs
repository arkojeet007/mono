// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::mainview::harness::container;

#[test]
fn front_queue_keeps_updating_without_keyboard_focus_and_suspends_when_hidden() {
    let (mut v, _w) = container();
    assert!(v.open_queue(Open::default()));
    assert_eq!(
        v.tabs().active_tab().view.icon(),
        Some(koru_draw::icons::TRAY)
    );
    assert_eq!(
        v.tabs().active_tab().label,
        koru_i18n::t(crate::format::lang(), koru_i18n::Key::QueueInbox)
    );
    v.window_focused = false;
    v.sync_queue();
    let TabView::BotQueue(page) = &v.tabs().active_tab().view else {
        panic!("queue should be visible")
    };
    assert!(koru_workspace_host::View::maintenance_deadline(page.as_ref()).is_some());
    assert!(v.open_metrics(MetricsScope::Workspace));
    v.sync_queue();
    let page = v
        .tabs()
        .iter()
        .find_map(|tab| match &tab.view {
            TabView::BotQueue(page) => Some(page),
            _ => None,
        })
        .unwrap();
    assert!(koru_workspace_host::View::maintenance_deadline(page.as_ref()).is_none());
}
