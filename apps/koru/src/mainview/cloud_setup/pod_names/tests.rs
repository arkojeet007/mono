// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_agent_wire::AccountStage;

fn pod(name: &str, bot: Uuid) -> BotPod {
    BotPod {
        id: Uuid::new_v4().to_string(),
        name: name.into(),
        region: "us".into(),
        status: "full".into(),
        desktop: false,
        bots: vec![bot.to_string()],
        ..Default::default()
    }
}

#[test]
fn assignments_follow_the_bot_across_renames_and_clear_on_sign_out() {
    let owner = Uuid::new_v4();
    let [a, b] = [Uuid::new_v4(), Uuid::new_v4()];
    let local_scope = Uuid::new_v4();
    let mut routes = Routes::placed_fixture(local_scope, &[a, b]);
    let mut account = AccountState {
        active_scope: 1,
        active_account_id: Some(owner.to_string()),
        stage: AccountStage::SignedIn,
        ..Default::default()
    };
    let mut cache = PodNames::default();
    cache.refresh(&mut routes, &account);
    for name in ["Pod A", "Studio"] {
        let (tx, rx) = mpsc::channel();
        cache.pending = Some(rx);
        tx.send(index(vec![pod("Pod B", b), pod(name, a)])).unwrap();
        cache.refresh(&mut routes, &account);
        assert_eq!(routes.pod_name(a, &account), Some(name));
        assert_eq!(routes.pod_name(b, &account), Some("Pod B"));
    }
    assert!(index(vec![pod("Pod B", a), pod("Pod A", a)]).is_none());
    let (tx, rx) = mpsc::channel();
    cache.reading = Some(rx);
    for pending in [true, true, false] {
        let previous = routes.clone();
        tx.send((a, (u64::from(pending), pending.then(Uuid::new_v4))))
            .unwrap();
        cache.refresh(&mut routes, &account);
        assert_eq!(routes.changed(&previous), [a].into());
        assert_eq!(routes.pod_queue(a, &account), Some(pending));
        assert_eq!(routes.pod_queue(b, &account), Some(false));
    }
    tx.send((a, (1, Some(Uuid::new_v4())))).unwrap();
    account.active_scope += 1;
    assert_eq!(routes.pod_name(a, &account), None);
    account.active_scope -= 1;
    account.active_account_id = Some(local_scope.to_string());
    assert_eq!(routes.pod_name(a, &account), None);
    cache.refresh(&mut routes, &account);
    assert!(routes.pod_reviews.is_empty());
    assert!(cache.names.is_empty());
    account.active_account_id = None;
    assert_eq!(routes.pod_name(a, &account), None);
    cache.refresh(&mut routes, &account);
    assert!(cache.names.is_empty());
    assert!(cache.pods.is_empty());
}

#[test]
fn transient_pod_fetch_failure_retains_last_known_pods_until_account_changes() {
    let owner = Uuid::new_v4();
    let bot_a = Uuid::new_v4();
    let local_scope = Uuid::new_v4();
    let mut routes = Routes::placed_fixture(local_scope, &[bot_a]);
    let mut account = AccountState {
        active_scope: 1,
        active_account_id: Some(owner.to_string()),
        stage: AccountStage::SignedIn,
        ..Default::default()
    };
    let mut cache = PodNames::default();
    cache.refresh(&mut routes, &account);

    // Seed a successful fetch.
    let (tx, rx) = mpsc::channel();
    cache.pending = Some(rx);
    tx.send(index(vec![pod("Pod A", bot_a)])).unwrap();
    cache.refresh(&mut routes, &account);
    assert_eq!(routes.pods(&account).len(), 1);
    assert_eq!(routes.pod_name(bot_a, &account), Some("Pod A"));

    // Transient None result retains last known pods & names.
    let (tx, rx) = mpsc::channel();
    cache.pending = Some(rx);
    tx.send(None).unwrap();
    cache.refresh(&mut routes, &account);
    assert_eq!(routes.pods(&account).len(), 1);
    assert_eq!(routes.pod_name(bot_a, &account), Some("Pod A"));

    // Disconnected channel also retains last known pods & names.
    let (tx, rx) = mpsc::channel();
    cache.pending = Some(rx);
    drop(tx);
    cache.refresh(&mut routes, &account);
    assert_eq!(routes.pods(&account).len(), 1);
    assert_eq!(routes.pod_name(bot_a, &account), Some("Pod A"));

    // Account switch clears cached pods & names.
    account.active_account_id = Some(Uuid::new_v4().to_string());
    cache.refresh(&mut routes, &account);
    assert!(routes.pods(&account).is_empty());
    assert!(cache.pods.is_empty());
    assert!(cache.names.is_empty());
}
