// SPDX-License-Identifier: MPL-2.0
use super::*;

fn ticket(bot: Uuid, owner: Uuid, paired: bool, treg: bool) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "owner": owner, "bot": bot, "thread": Uuid::new_v5(&bot,b"thread"),
        "key": format!("{}{}{}",if paired {"b11a0001"} else {"00000000"},bot.simple(),"a".repeat(24)),
        "port": if treg {32770} else {32769}, "treg": treg
    }))
    .unwrap()
}

#[test]
fn host_choice_accepts_another_bot_but_reserves_one_remote_slot() {
    let owner = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let mut routes = Routes {
        agent37: true,
        ..Routes::default()
    };
    let local = Uuid::new_v4();
    assert!(routes.can_move(bot));
    routes.observe(local, &ticket(local, owner, false, false));
    assert!(routes.can_move(bot));
    let remote = serde_json::json!({
        "owner":owner, "bot":bot, "thread":Uuid::new_v4(),
        "key":format!("a3700001{}", "b".repeat(56)), "remote":true, "port":32770
    });
    routes.observe(bot, &serde_json::to_vec(&remote).unwrap());
    assert!(routes.can_view(bot) && routes.can_return(bot));
    assert!(routes.can_view(local));
    assert!(!routes.can_move(Uuid::new_v4()));
    routes.agent37 = false;
    assert!(!routes.can_return(bot));
}

#[test]
fn one_selected_pilot_can_join_an_existing_same_owner_computer() {
    let owner = Uuid::new_v4();
    let local = Uuid::new_v4();
    let pilot = Uuid::new_v4();
    let mut routes = Routes::default();
    routes.observe(local, &ticket(local, owner, false, false));
    assert!(!routes.can_move(pilot));
    let marker = format!("vm-{}.pilot", pilot.simple());
    assert_eq!(pilot_id(&marker), Some(pilot));
    assert_eq!(ticket_id(&marker), None);
    routes.pilots.insert(pilot);
    assert!(routes.can_move(pilot));
    assert!(!routes.contains(pilot));
    assert!(!routes.can_move(Uuid::new_v4()));
    let remote = serde_json::json!({
        "owner":owner, "bot":pilot, "thread":Uuid::new_v4(),
        "key":format!("a3700001{}", "b".repeat(56)), "remote":true, "port":32770
    });
    for (name, bad) in [
        ("owner", serde_json::json!(Uuid::new_v4())),
        ("thread", serde_json::json!(Uuid::new_v5(&local, b"thread"))),
        ("remote", serde_json::json!(false)),
        ("port", serde_json::json!(32769)),
        ("key", serde_json::json!("a".repeat(64))),
    ] {
        let mut wrong = routes.clone();
        let mut other = remote.clone();
        other[name] = bad;
        wrong.observe(pilot, &serde_json::to_vec(&other).unwrap());
        assert!(!wrong.can_view(pilot) && !wrong.can_return(pilot));
        assert!(!wrong.legacy_viewer_allowed());
    }
    routes.observe(pilot, &serde_json::to_vec(&remote).unwrap());
    for bot in [local, pilot] {
        assert!(routes.can_view(bot) && routes.can_return(bot));
        assert!(!routes.can_move(bot));
    }
    assert!(!routes.legacy_viewer_allowed());
    routes.mark(local, false);
    assert!(routes.can_return(pilot));
    assert!(!routes.legacy_viewer_allowed());
    routes.pilots.clear();
    assert!(!routes.can_view(pilot) && !routes.can_return(pilot));
    assert!(!routes.legacy_viewer_allowed());
}

#[test]
fn switching_and_reconnecting_only_invalidates_the_changed_bot() {
    let owner = Uuid::new_v4();
    let alpha = Uuid::new_v4();
    let beta = Uuid::new_v4();
    let mut routes = Routes::default();
    routes.observe(alpha, &ticket(alpha, owner, true, false));
    routes.observe(beta, &ticket(beta, owner, true, true));
    assert!(!routes.legacy_viewer_allowed());
    for id in [alpha, beta, alpha] {
        assert!(routes.can_view(id));
        assert!(!routes.can_return(id));
        assert_eq!(routes.treg(id), id == beta);
    }
    assert!(!routes.can_view(Uuid::new_v4()));
    let mut replaced = Routes::default();
    replaced.observe(beta, &ticket(beta, owner, true, true));
    replaced.observe(alpha, &ticket(alpha, owner, true, true));
    assert_eq!(routes.changed(&replaced), BTreeSet::from([alpha]));
    replaced.mark(alpha, false);
    assert_eq!(routes.changed(&replaced), BTreeSet::from([alpha]));
    assert!(replaced.can_view(beta));
    assert!(!replaced.can_return(beta));
    assert!(!replaced.legacy_viewer_allowed());
}

#[test]
fn wrong_identity_ambiguous_and_partial_tickets_never_enable_fallback() {
    let owner = Uuid::new_v4();
    let alpha = Uuid::new_v4();
    let beta = Uuid::new_v4();
    for bytes in [
        vec![],
        b"starting".to_vec(),
        ticket(alpha, owner, true, false),
        ticket(beta, Uuid::new_v4(), true, false),
        ticket(beta, owner, false, false),
    ] {
        let mut routes = Routes::default();
        routes.observe(alpha, &ticket(alpha, owner, true, false));
        routes.observe(beta, &bytes);
        assert!(routes.contains(beta));
        assert!(!routes.can_view(beta));
        assert!(!routes.legacy_viewer_allowed());
    }
    let mut routes = Routes::default();
    let name = format!("vm-{}.json", alpha.simple());
    let alias = name.to_ascii_uppercase();
    routes.observe(
        ticket_id(&name).unwrap(),
        &ticket(alpha, owner, false, false),
    );
    assert!(routes.can_view(alpha) && routes.legacy_viewer_allowed());
    assert!(routes.can_return(alpha));
    routes.observe(
        ticket_id(&alias).unwrap(),
        &ticket(alpha, owner, false, false),
    );
    assert!(!routes.can_view(alpha) && !routes.legacy_viewer_allowed());
    assert!(!routes.can_return(alpha) && routes.needs_retry());
    assert_eq!(ticket_id(&format!("{name}.tmp")), None);
}

#[test]
fn unreadable_state_blocks_the_legacy_helper_even_after_a_success_event() {
    let mut routes = Routes::default();
    let id = Uuid::new_v4();
    routes.observe(id, b"{");
    routes.mark(id, true);
    assert!(routes.contains(id) && routes.needs_retry());
    assert!(!routes.can_view(id) && !routes.can_return(id));
    assert!(!routes.legacy_viewer_allowed());
}
