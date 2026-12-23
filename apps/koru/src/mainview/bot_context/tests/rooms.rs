// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::bots::view::context_library::{
    CHAT_MENU,
    room::{self, Command as Room},
};
use koru_ai_core::bots::references::{ReferenceParticipant, RoomInfo, RoomThread};

fn gossip(owner: &Bot) -> RoomThread {
    let participants = (0..10)
        .map(|i| ReferenceParticipant {
            bot_id: if i == 0 { owner.id } else { BotId::mint() }.as_uuid(),
            name: format!("Member {i}"),
            avatar: Some(i),
            active: true,
            deleted: false,
        })
        .collect();
    RoomThread {
        thread: owner.main_chat.as_uuid(),
        bot: Some(owner.id.as_uuid()),
        settings_revision: Some(1),
        title: "Gossip".into(),
        revision: 1,
        lifecycle: "active".into(),
        held_by: None,
        updated_at_ms: 0,
        room: RoomInfo {
            workspace_id: owner.home_workspace.as_uuid(),
            lead_bot: Some(owner.id.as_uuid()),
            last_active_bot: None,
            hop_count: 0,
            hop_limit: 4,
            paused_reason: None,
            pause_target: None,
            queue_target: None,
            participants,
        },
    }
}
#[test]
fn ten_members_keep_four_stable_faces_and_the_last_overflow_choice() {
    let owner = bot();
    let (mut view, _commands, _answers) = loaded(&owner, vec![], None);
    let mut listed = gossip(&owner);
    let ids: Vec<_> = listed
        .room
        .participants
        .iter()
        .map(|m| BotId::from_uuid(m.bot_id))
        .collect();
    assert!(view.sync_room(Some(&listed)));
    let panel = view.room_panel.as_mut().unwrap();
    assert_eq!(panel.split(400.), (ids[..5].to_vec(), ids[5..].to_vec()));
    assert!(panel.choose(Some(ids[8])));
    let (visible, hidden) = panel.split(400.);
    assert_eq!(visible[..4], ids[..4]);
    assert_eq!(visible[4], ids[8]);
    assert!(hidden.contains(&ids[4]));
    assert_eq!(hidden.len(), 5);
    assert!(panel.split(250.).0.contains(&ids[8]));
    assert!(panel.choose(Some(ids[0])));
    assert_eq!(visible, panel.split(400.).0);
    assert!(panel.choose(Some(ids[8])));
    listed.room.participants[8].active = false;
    listed.room.participants[1].deleted = true;
    listed.revision += 1;
    assert!(view.sync_room(Some(&listed)));
    let panel = view.room_panel.as_mut().unwrap();
    assert_eq!(panel.selected, None);
    assert_eq!(panel.members().count(), 8);
    assert!(!panel.choose(Some(ids[8])));
    assert!(!panel.choose(Some(ids[1])));
}
#[test]
fn room_member_menu_tracks_hover_focus_and_secondary_click() {
    use crate::mainview::MenuAction;
    let (mut v, mut w) = on_document();
    let owner = bot();
    let (mut view, _commands, _answers) = loaded(&owner, vec![], None);
    let listed = gossip(&owner);
    let guest = BotId::from_uuid(listed.room.participants[1].bot_id);
    assert!(view.sync_room(Some(&listed)));
    v.tabs_mut().push(Tab::bot(view));
    v.context.set_immediately(true);
    v.relayout();
    v.sync_bot_context();
    let icon = |v: &MainView| {
        v.bot_context
            .with_frame(|frame| frame.rect_of("Room member menu icon"))
            .flatten()
    };
    let row = rect(&v, room::member_key(guest));
    let (x, y) = row.centre();
    assert!(icon(&v).is_none());
    v.bot_context_hover(x, y);
    assert!(icon(&v).is_some());
    assert_eq!(row.centre(), rect(&v, room::member_key(guest)).centre());
    v.bot_context_hover(0., 0.);
    assert!(icon(&v).is_none());
    v.bot_context.focus = Some(room::actions_key(guest));
    assert!(icon(&v).is_some());
    v.bot_context.focus = None;
    assert!(v.context_menu(&mut w.ws, x, y));
    let menu = v.menu.take().unwrap();
    let chat = koru_ai_core::ChatId::from_uuid(listed.thread);
    assert_eq!(
        menu.items(),
        &[
            MenuAction::RoomPanel(Room::MakeLeader(chat, guest)),
            MenuAction::RoomPanel(Room::Remove(chat, guest))
        ]
    );
    let (x, y) = rect(&v, room::member_key(owner.id)).centre();
    assert!(v.context_menu(&mut w.ws, x, y));
    assert!(v.menu.is_none());
}

#[test]
fn room_overview_and_quick_switch_keep_chat_owner_and_isolate_member_content() {
    let (mut v, mut w) = on_document();
    let owner = bot();
    let (mut view, _commands, _answers) = loaded(&owner, vec![page(&owner)], None);
    let listed = gossip(&owner);
    assert!(view.sync_room(Some(&listed)));
    assert_eq!(view.label(), "Gossip");
    let member = BotId::from_uuid(listed.room.participants[8].bot_id);
    v.tabs_mut().push(Tab::bot(view));
    let tab = v.tabs().active_tab().id;
    v.context.set_immediately(true);
    v.relayout();
    v.sync_bot_context();
    assert_eq!(v.bot_context.action(CHAT_MENU), Some(Action::ChatMenu));
    click(&mut v, &mut w.ws, CHAT_MENU);
    let menu = v.menu.take().expect("room menu");
    assert_eq!(
        menu.items()[0].shortcut_id(),
        Some(koru_keys::ShortcutId::ToggleContext)
    );
    assert_eq!(
        menu.items()[1].shortcut_id(),
        Some(koru_keys::ShortcutId::FindInChat)
    );
    assert!(matches!(
        menu.items().first(),
        Some(crate::mainview::MenuAction::RoomPanel(Room::Overview))
    ));
    assert!(
        menu.items()
            .contains(&crate::mainview::MenuAction::RoomPanel(Room::Rename))
    );
    assert!(
        !menu
            .items()
            .contains(&crate::mainview::MenuAction::RoomPanel(Room::Add))
    );
    click(&mut v, &mut w.ws, room::member_key(owner.id));
    assert!(v.bot_context_current());
    assert_eq!(v.context_view.section(), Section::BotActivity);
    check_header(&v);
    let more = rect(&v, room::MORE);
    let close = rect(&v, room::CLOSE);
    assert!(more.x + more.w <= close.x + 0.5);
    assert!(close.x + close.w <= v.bot_context.area.x + v.bot_context.area.w + 0.5);
    click(&mut v, &mut w.ws, room::MORE);
    let menu = v.menu.take().expect("overflow opens under the count");
    let hidden = v
        .bot_context
        .data
        .as_ref()
        .unwrap()
        .room
        .as_ref()
        .unwrap()
        .split(v.bot_context.area.w)
        .1;
    let actions: Vec<_> = hidden
        .iter()
        .map(|id| crate::mainview::MenuAction::RoomPanel(Room::Inspect(*id)))
        .collect();
    assert_eq!(menu.items(), actions);
    assert!(v.enabled_items(&menu).iter().all(|enabled| *enabled));
    let item = menu.items()[hidden.iter().position(|&id| id == member).unwrap()];
    assert_eq!(item.label(), "Member 8");
    assert!(v.run_menu_action_for_test(menu.subject, item));
    assert!(v.bot_context_current());
    let data = v.bot_context.data.as_ref().unwrap();
    assert_eq!(data.bot, member);
    assert_eq!(data.name, "Member 8");
    check_header(&v);
    assert!(data.pages.is_empty());
    assert!(v.asking_bot_tab(tab, owner.id).is_some());
    assert!(v.routine_context_tab_mut(tab, owner.id).is_none());
    assert_eq!(
        v.routine_context_tab_mut(tab, member).unwrap().chat_id(),
        owner.main_chat
    );
    click(&mut v, &mut w.ws, ARTIFACTS_SECTION);
    click(&mut v, &mut w.ws, room::member_key(owner.id));
    assert_eq!(v.context_view.section(), Section::Artifacts);
    assert!(v.routine_context_tab_mut(tab, member).is_none());
    click(&mut v, &mut w.ws, room::OVERVIEW);
    assert!(
        v.bot_context
            .data
            .as_ref()
            .unwrap()
            .room
            .as_ref()
            .unwrap()
            .selected
            .is_none()
    );
    assert_eq!(v.tabs().active_tab().id, tab);
    assert!(!v.rename_active_room(
        owner.main_chat,
        listed.revision + 1,
        "Wrong revision".into()
    ));
    click(&mut v, &mut w.ws, room::CLOSE);
    assert!(!v.context.is_open());
}

#[test]
fn room_members_mark_cloud_bots_with_cloud_badges_and_leave_local_bots_plain() {
    use koru_ai_ui::bot_move::Badge;
    let (mut v, _w) = on_document();
    let owner = bot();
    let (mut view, _commands, _answers) = loaded(&owner, vec![], None);
    let listed = gossip(&owner);
    let cloud_ready = BotId::from_uuid(listed.room.participants[1].bot_id);
    let cloud_disconnected = BotId::from_uuid(listed.room.participants[2].bot_id);
    let local_member = BotId::from_uuid(listed.room.participants[3].bot_id);
    let now = std::time::Instant::now();
    v.explore.bots_mut().set_move_badges(vec![
        (cloud_ready, Badge::Ready, now),
        (cloud_disconnected, Badge::Disconnected, now),
    ]);
    assert!(view.sync_room(Some(&listed)));
    v.tabs_mut().push(Tab::bot(view));
    v.context.set_immediately(true);
    v.relayout();
    v.sync_bot_context();

    let panel = v
        .bot_context
        .data
        .as_ref()
        .and_then(|d| d.room.as_ref())
        .expect("room overview data");
    assert_eq!(panel.cloud.get(&cloud_ready), Some(&Badge::Ready));
    assert_eq!(
        panel.cloud.get(&cloud_disconnected),
        Some(&Badge::Disconnected)
    );
    assert_eq!(panel.cloud.get(&local_member), None);
    assert_eq!(panel.cloud.get(&owner.id), None);
    // Ensure painting/layout of the member row succeeds with both cloud and local faces.
    let _ = rect(&v, room::member_key(cloud_ready));
    let _ = rect(&v, room::member_key(local_member));
}
