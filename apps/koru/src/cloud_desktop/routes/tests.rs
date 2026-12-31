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

fn hosted_ticket(bot: Uuid, owner: Uuid, slot: u16) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "owner":owner, "bot":bot, "thread":Uuid::new_v5(&bot,b"thread"),
        "key":format!("a3700001{slot:056x}"), "remote":true, "port":32800 + slot
    }))
    .unwrap()
}

impl Routes {
    pub(crate) fn account_pod_fixture() -> Self {
        Self {
            host: Host::Shared,
            pool: true,
            light_available: true,
            ..Self::default()
        }
    }

    pub(crate) fn shared_fixture(owner: Uuid, bots: &[Uuid]) -> Self {
        let mut routes = Self {
            host: Host::Shared,
            ..Self::default()
        };
        for (slot, &bot) in bots.iter().enumerate() {
            routes.observe(bot, &hosted_ticket(bot, owner, slot as u16));
        }
        routes
    }

    pub(crate) fn placed_fixture(owner: Uuid, bots: &[Uuid]) -> Self {
        Self {
            pool: true,
            ..Self::shared_fixture(owner, bots)
        }
    }
}

#[test]
fn pool_capacity_is_per_pod_while_pilot_capacity_stays_local() {
    let mut routes = Routes::account_pod_fixture();
    let owner = Uuid::new_v4();
    for slot in 0..10 {
        let bot = Uuid::new_v4();
        routes.observe(bot, &hosted_ticket(bot, owner, slot));
    }
    let next = Uuid::new_v4();
    assert!(routes.allows_shared(next, 0));
    routes.pool = false;
    assert!(!routes.allows_shared(next, 0));
}

#[test]
fn cloud_location_is_specific_to_a_live_account_route() {
    let bot = Uuid::new_v4();
    let mut routes = Routes::account_pod_fixture();
    assert_eq!(routes.location(bot).1, "This device");
    routes.observe(bot, &hosted_ticket(bot, Uuid::new_v4(), 1));
    assert_eq!(
        routes.location(bot),
        (Routes::ACCOUNT_POD, "Running · Desktop mode")
    );
    assert_eq!(routes.location(Uuid::new_v4()).1, "This device");
    routes.disconnected.insert(bot);
    assert_eq!(routes.location(bot).1, "Connection interrupted");
    routes.set_rejoining(std::iter::once(bot));
    assert_eq!(routes.location(bot).1, "Reconnecting to cloud…");
    routes.observe_listeners(&BTreeSet::from([32801]));
    assert!(!routes.reconnecting(bot));
    assert_eq!(routes.location(bot).1, "Running · Desktop mode");
    let local = Uuid::new_v4();
    routes.observe(local, &ticket(local, Uuid::new_v4(), false, false));
    assert_eq!(routes.location(local).0, "Local VM");
}

#[test]
fn only_an_unambiguous_pool_offers_account_pod_moves() {
    let mut routes = Routes::account_pod_fixture();
    assert!(routes.account_pod());
    routes.pool = false;
    assert!(!routes.account_pod());
    routes.pool = true;
    routes.host = Host::Single;
    assert!(!routes.account_pod());
    routes.host = Host::Shared;
    routes.pilots.insert(Uuid::new_v4());
    assert!(!routes.account_pod());
}

#[test]
fn light_bot_can_return_but_only_its_desktop_sibling_can_open_a_viewer() {
    let [owner, a, b] = [(); 3].map(|_| Uuid::new_v4());
    let mut routes = Routes::shared_fixture(owner, &[a]);
    let mut ticket: serde_json::Value =
        serde_json::from_slice(&hosted_ticket(b, owner, 1)).unwrap();
    ticket["light"] = true.into();
    routes.observe(b, &serde_json::to_vec(&ticket).unwrap());
    assert!(routes.reachable(a) && routes.reachable(b));
    assert!(routes.can_view(a) && routes.can_return(a));
    assert_eq!(routes.preview(a).unwrap().0.bot, a);
    assert!(routes.preview(b).is_none());
    assert!(!routes.can_view(b) && routes.can_return(b));
    assert!(!routes.supports_light());
    assert_eq!(routes.switch_target(a), None);
    routes.light_available = true;
    assert!(routes.supports_light());
    assert!(routes.can_switch(a, true) && routes.can_switch(b, false));
    assert!(!routes.can_switch(a, false) && !routes.can_switch(b, true));
    for n in 2..4 {
        let sibling = Uuid::new_v4();
        routes.observe(sibling, &hosted_ticket(sibling, owner, n));
    }
    assert!(!routes.can_switch(b, false));
    assert!(routes.can_switch(a, true));
    routes.disconnected.insert(a);
    assert!(!routes.can_switch(a, true));
}
#[test]
fn only_the_closed_placement_can_return_without_a_carrier() {
    use sha2::{Digest, Sha256};
    let [owner, bot, other] = [(); 3].map(|_| Uuid::new_v4());
    let mut routes = Routes::account_pod_fixture();
    let ticket = hosted_ticket(bot, owner, 0);
    routes.observe(bot, &ticket);
    routes.observe(other, &hosted_ticket(other, owner, 1));
    routes.observe_listeners(&BTreeSet::new());
    assert!(!routes.can_return(bot) && routes.needs_rejoin(bot));
    let Some(State::Active(stamp)) = routes.bots.get_mut(&bot) else {
        panic!()
    };
    let mut canonical: serde_json::Value = serde_json::from_slice(&ticket).unwrap();
    canonical.sort_all_objects();
    let receipt = |phase| {
        serde_json::to_vec(&serde_json::json!({
            "scope": [owner, Uuid::new_v4(), bot, "claude"],
            "phase": phase, "transfer": Uuid::new_v4(),
            "ticket": format!("{:x}", Sha256::digest(serde_json::to_vec(&canonical).unwrap())),
        }))
        .unwrap()
    };
    for phase in ["cloud", "outgoing", "incoming"] {
        assert!(!closed_for(&receipt(phase), &ticket, &stamp.route));
    }
    assert!(!closed_for(
        &receipt("closed"),
        &hosted_ticket(bot, owner, 2),
        &stamp.route
    ));
    stamp.return_ready = closed_for(&receipt("closed"), &ticket, &stamp.route);
    assert!(routes.can_return(bot) && !routes.needs_rejoin(bot));
    assert!(!routes.can_view(bot) && !routes.can_switch(bot, true));
    assert!(!routes.can_return(other) && routes.needs_rejoin(other));
}

#[test]
fn lost_carriers_remain_reserved_and_do_not_disable_healthy_siblings() {
    let [a, b, c, d] = [(); 4].map(|_| Uuid::new_v4());
    let all = Routes::shared_fixture(Uuid::new_v4(), &[a, b, c]);
    let mut current = all.clone();
    current.observe_listeners(&BTreeSet::from([32800]));
    assert!(current.can_view(a) && current.can_return(a));
    for id in [b, c] {
        assert!(current.disconnected(id) && current.contains(id));
        assert!(!current.can_view(id) && !current.can_return(id));
    }
    assert!(current.allows_shared(d, 0));
    assert!(current.desktop_full());
    assert!(!current.allows_shared(d, 2));
    assert_eq!(current.changed(&all), BTreeSet::from([b, c]));
    current.observe_listeners(&BTreeSet::from([32800, 32801, 32802]));
    assert!(current.changed(&all).is_empty());
}

#[test]
fn cloud_moves_count_pending_siblings_without_exposing_a_viewer() {
    let owner = Uuid::new_v4();
    let [live, a, b, c] = [(); 4].map(|_| Uuid::new_v4());
    let mut routes = Routes::shared_fixture(owner, &[live]);
    for bot in [a, b, Uuid::new_v4(), Uuid::new_v4()] {
        assert!(routes.allows_shared(bot, 0));
        let thread = Uuid::new_v4();
        routes.observe(
            bot,
            &serde_json::to_vec(&serde_json::json!({
                "state":"starting", "remote":true, "bot":bot, "owner":owner, "thread":thread
            }))
            .unwrap(),
        );
        assert!(!routes.can_view(bot) && !routes.can_return(bot));
        assert!(routes.can_view(live) && !routes.needs_retry());
        assert!(!routes.accepts_identity(owner, thread));
        assert!(!routes.accepts_identity(Uuid::new_v4(), Uuid::new_v4()));
        assert!(!routes.allows_shared(c, 3));
    }
    assert!(!routes.allows_shared(c, 0));
    routes.observe(c, br#"{"state":"starting","remote":true}"#);
    assert!(routes.needs_retry() && !routes.can_view(live));
}

#[test]
fn local_vm_is_only_available_in_internal_builds() {
    use koru_channel::ReleaseChannel;
    let owner = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let shared = Routes::shared_fixture(owner, &[]);
    let full = Routes::shared_fixture(owner, &[(); 5].map(|_| Uuid::new_v4()));
    for channel in ReleaseChannel::PUBLIC {
        for routes in [&Routes::default(), &shared, &full] {
            assert!(!routes.allows_move_on(bot, "m1", channel));
        }
        assert!(shared.allows_move_on(bot, "s1", channel));
        assert!(!full.allows_move_on(bot, "s1", channel));
    }
    assert!(shared.allows_move_on(bot, "m1", ReleaseChannel::Internal));
}

#[test]
fn only_a_missing_pool_listener_requests_rejoin() {
    let owner = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let local = Uuid::new_v4();
    let mut routes = Routes::shared_fixture(owner, &[]);
    routes.observe(bot, &hosted_ticket(bot, owner, 0));
    routes.observe(local, &ticket(local, owner, false, false));
    routes.observe_listeners(&BTreeSet::new());
    assert!(!routes.needs_rejoin(bot));
    routes.pool = true;
    assert!(routes.needs_rejoin(bot));
    assert!(!routes.needs_rejoin(local));
    assert_eq!(routes.switch_target(bot), None);
    routes.disconnected.clear();
    assert!(!routes.needs_rejoin(bot));
}

#[test]
fn shared_routes_keep_each_viewer_and_chat_separate_through_return_and_reconnect() {
    let owner = Uuid::new_v4();
    let local = Uuid::new_v4();
    let mut routes = Routes::shared_fixture(owner, &[]);
    let bots = [(); 5].map(|_| Uuid::new_v4());
    for (slot, bot) in bots.into_iter().enumerate() {
        assert!(routes.can_move(bot) && routes.allows_move(bot, "s1"));
        assert!(!routes.allows_move(bot, "a1"));
        let mut ticket: serde_json::Value =
            serde_json::from_slice(&hosted_ticket(bot, owner, slot as u16)).unwrap();
        ticket["light"] = (slot >= 3).into();
        assert_eq!(routes.desktop_full(), slot >= 3);
        routes.observe(bot, &serde_json::to_vec(&ticket).unwrap());
        assert_eq!(routes.can_view(bot), slot < 3);
        assert!(!routes.can_move(bot));
        assert!(routes.allows_move_on(local, "m1", koru_channel::ReleaseChannel::Internal));
    }
    assert!(!routes.allows_move(local, "s1"));
    assert!(!routes.can_move(local));
    assert!(!routes.accepts_identity(Uuid::new_v4(), Uuid::new_v4()));
    assert!(!routes.accepts_identity(owner, Uuid::new_v5(&bots[1], b"thread")));
    assert!(routes.accepts_identity(owner, Uuid::new_v4()));
    routes.observe(local, &ticket(local, owner, false, false));
    assert!(!routes.can_move(Uuid::new_v4()));
    for id in bots.into_iter().chain([local, bots[0]]) {
        assert!(routes.reachable(id) && routes.can_return(id));
    }
    assert!(!routes.legacy_viewer_allowed());
    for host in [Host::Absent, Host::Invalid, Host::Single] {
        let mut stale = routes.clone();
        stale.host = host;
        assert!(!stale.can_return(bots[0]) && !stale.can_view(local));
    }
    let before = routes.clone();
    routes.mark(bots[1], false);
    assert_eq!(routes.changed(&before), BTreeSet::from([bots[1]]));
    assert!(routes.allows_move(bots[1], "s1") && !routes.allows_move(bots[1], "m1"));
    assert!(routes.can_return(local) && routes.can_view(bots[2]));
    routes.observe(bots[1], &hosted_ticket(bots[1], owner, 5));
    assert!(routes.can_view(bots[1]));
    assert_eq!(routes.changed(&before), BTreeSet::from([bots[1]]));
}

#[test]
fn a_conflict_between_two_siblings_blocks_the_third_bot_too() {
    let owner = Uuid::new_v4();
    let ids = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
    for conflict in ["owner", "key", "port", "thread", "pilot", "partial"] {
        let mut routes = Routes {
            host: Host::Shared,
            ..Routes::default()
        };
        for (slot, id) in ids.into_iter().enumerate() {
            let mut value = serde_json::json!({
                "owner":owner, "bot":id, "thread":Uuid::new_v5(&id,b"thread"),
                "key":format!("a3700001{slot:056x}"), "remote":true, "port":32800 + slot
            });
            if slot == 2 {
                match conflict {
                    "owner" => value["owner"] = serde_json::json!(Uuid::new_v4()),
                    "key" => value["key"] = serde_json::json!(format!("a3700001{:056x}", 1)),
                    "port" => value["port"] = serde_json::json!(32801),
                    "thread" => {
                        value["thread"] = serde_json::json!(Uuid::new_v5(&ids[1], b"thread"))
                    }
                    "pilot" => {
                        routes.pilots.insert(id);
                    }
                    _ => value = serde_json::json!({"state":"starting"}),
                }
            }
            routes.observe(id, &serde_json::to_vec(&value).unwrap());
        }
        assert!(!routes.can_view(ids[0]) && !routes.can_return(ids[0]));
        assert!(!routes.can_move(Uuid::new_v4()) && !routes.legacy_viewer_allowed());
    }
}

#[test]
fn host_choice_accepts_another_bot_but_reserves_one_remote_slot() {
    let owner = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let mut routes = Routes {
        host: Host::Single,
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
    routes.host = Host::Absent;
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

#[test]
fn read_in_root_defaults_to_native_pool_without_markers_and_reads_handoffs() {
    use sha2::{Digest, Sha256};

    let root = tempfile::tempdir().unwrap();
    let fresh = Routes::read_in_root(root.path()).unwrap();
    assert!(fresh.account_pod());
    assert!(fresh.supports_light());
    assert!(fresh.is_empty());
    assert!(fresh.allows_shared(Uuid::new_v4(), 0));

    let owner = Uuid::new_v4();
    let workspace = Uuid::new_v4();
    let bot = Uuid::new_v4();
    let state = state_dir(root.path());
    let handoffs = handoffs_dir(root.path());
    std::fs::create_dir_all(&state).unwrap();
    std::fs::create_dir_all(&handoffs).unwrap();

    let ticket_bytes = hosted_ticket(bot, owner, 3);
    std::fs::write(
        state.join(format!("vm-{}.json", bot.simple())),
        &ticket_bytes,
    )
    .unwrap();
    let mut canonical: serde_json::Value = serde_json::from_slice(&ticket_bytes).unwrap();
    canonical.sort_all_objects();
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&canonical).unwrap())
    );
    let receipt = serde_json::json!({
        "phase": "closed",
        "scope": [owner, workspace, bot, "claude"],
        "ticket": digest,
        "transfer": Uuid::new_v4(),
    });
    std::fs::write(
        handoffs.join(format!("{bot}.json")),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();
    std::fs::write(handoffs.join(format!("{bot}.pending")), b"packed").unwrap();

    let loaded = Routes::read_in_root(root.path()).unwrap();
    assert!(loaded.account_pod());
    assert!(loaded.contains(bot));
    assert!(loaded.return_ready(bot));
    assert!(loaded.can_return(bot));
}
