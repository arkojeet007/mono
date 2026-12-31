// SPDX-License-Identifier: MPL-2.0

//! Koru closed (S4; PLAN Increment 7): the helper starts the Agent of the
//! root it serves, and the whole of it has the one 15-second budget (R11).
//! The Agents here are fakes on temporary roots; none is ever started.

use std::cell::Cell;
use std::sync::mpsc;

use super::*;

/// What the budget may be overrun by: one poll, one timer's lateness.
const MARGIN: Duration = Duration::from_millis(500);

fn temporary_root() -> (tempfile::TempDir, Root) {
    let dir = tempfile::tempdir().unwrap();
    let root = Root {
        path: dir.path().to_path_buf(),
        explicit: true,
    };
    (dir, root)
}

/// An Agent on `root` that binds after `after`, accepts once and never
/// greets, until told to stop.
fn silent_agent(root: &Root, after: Duration) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let endpoint = crate::root::agent_endpoint(root).unwrap();
    let (stop, stopped) = mpsc::channel::<()>();
    let agent = std::thread::spawn(move || {
        if stopped.recv_timeout(after).is_ok() {
            return;
        }
        let Ok(listener) = koru_ipc::Listener::bind(endpoint) else {
            return;
        };
        let held = listener.accept();
        let _ = stopped.recv();
        drop(held);
    });
    (stop, agent)
}

#[test]
fn a_cold_root_is_started_once_and_a_start_that_fails_is_koru_unavailable_at_once() {
    let (_dir, root) = temporary_root();
    let starts = Cell::new(0);
    let started = Instant::now();
    let (end, out) = run_starting(Some(&root), &[hello(serde_json::json!({}))], || {
        starts.set(starts.get() + 1);
        Err(koru_store_core::errors::Error::new(
            koru_store_core::Code::StoreUnreachable,
            "no Agent beside this build",
        ))
    });
    assert_eq!(starts.get(), 1);
    assert_eq!(end, End::Answered(Code::KoruUnavailable));
    assert_eq!(
        out,
        vec![FromHelper::error(
            Some(CLIP.parse().unwrap()),
            Code::KoruUnavailable
        )]
    );
    assert!(started.elapsed() < Duration::from_secs(2));
}

/// The plan's late fake Agent: started, and not there in time. `hello` is
/// answered `koru_unavailable` within 15 seconds and a small margin.
#[test]
fn an_agent_that_starts_late_is_answered_within_the_budget() {
    let (_dir, root) = temporary_root();
    let mut agent = None;
    let started = Instant::now();
    let (end, _) = run_starting(Some(&root), &[hello(serde_json::json!({}))], || {
        agent = Some(silent_agent(&root, REACH_KORU + Duration::from_secs(5)));
        Ok(())
    });
    let took = started.elapsed();
    assert_eq!(end, End::Answered(Code::KoruUnavailable));
    assert!(
        took >= REACH_KORU && took <= REACH_KORU + MARGIN,
        "{took:?}"
    );
    let (stop, agent) = agent.unwrap();
    let _ = stop.send(());
    agent.join().unwrap();
}

/// The plan's stalled greeting: an Agent that starts in time and never
/// greets. `hello` is answered within 15 seconds and a small margin.
#[test]
fn a_stalled_greeting_is_answered_within_the_budget() {
    let (_dir, root) = temporary_root();
    let mut agent = None;
    let started = Instant::now();
    let (end, _) = run_starting(Some(&root), &[hello(serde_json::json!({}))], || {
        agent = Some(silent_agent(&root, Duration::from_millis(200)));
        Ok(())
    });
    let took = started.elapsed();
    assert_eq!(end, End::Answered(Code::KoruUnavailable));
    assert!(took <= REACH_KORU + MARGIN, "{took:?}");
    let (stop, agent) = agent.unwrap();
    let _ = stop.send(());
    agent.join().unwrap();
}

/// TECHNICAL §10: with no workspace the Agent names, the newest workspace of
/// the newest Profile.
#[test]
fn the_fallback_is_the_newest_workspace_of_the_newest_profile() {
    use koru_store_core::ids::{ProfileId, WorkspaceId as StoreWorkspaceId};
    use koru_store_core::{Locale, Profile, Timestamp, Workspace};

    let at =
        |millis: i64| -> Timestamp { serde_json::from_value(serde_json::json!(millis)).unwrap() };
    let profile = |name: &str, millis: i64| {
        Profile::new(name, Locale::parse("en").unwrap(), at(millis)).unwrap()
    };
    let workspace = |owner: ProfileId, name: &str, at: i64| {
        let mut workspace: Workspace = serde_json::from_value(serde_json::json!({
            "id": StoreWorkspaceId::new(),
            "owner": owner,
            "name": name,
            "created_at": at,
        }))
        .unwrap();
        workspace.name = name.into();
        workspace
    };
    let (older, newer) = (profile("Older", 10), profile("Newer", 20));
    let workspaces = vec![
        workspace(older.id, "Older's newest", 300),
        workspace(newer.id, "Newer's first", 100),
        workspace(newer.id, "Newer's newest", 200),
    ];
    let chosen = newest(&[older.clone(), newer.clone()], &workspaces).unwrap();
    assert_eq!(chosen.name, "Newer's newest");
    assert_eq!(newest(&[older, newer], &[]), None);
}

/// A missing or invalid root (`Root::resolve` gives none) fails closed: no
/// Agent is started, for this root or any other, and nothing is reached.
#[test]
fn no_root_starts_nothing() {
    let starts = Cell::new(0);
    let reached = Cell::new(0);
    let input = framed(&[hello(serde_json::json!({}))]);
    let mut written = Vec::new();
    let end = serve_reaching(
        None,
        |root, deadline| {
            reached.set(reached.get() + 1);
            koru_api_client::Client::ensure_by_starting(
                koru_channel::segment(),
                root,
                deadline,
                || {
                    starts.set(starts.get() + 1);
                    Ok(())
                },
            )
        },
        &mut input.as_slice(),
        &mut written,
    );
    assert_eq!(end, End::Answered(Code::KoruUnavailable));
    assert_eq!((reached.get(), starts.get()), (0, 0));
    for koru_root in ["relative/root", "/nonexistent/koru-root"] {
        assert!(Root::resolve(Some(koru_root.into())).is_none());
    }
}

/// TECHNICAL §20, the first lookup after an Agent restart: the workspace the
/// Agent names keeps its figure; a workspace chosen because the recorded one
/// is gone, or because there was none, has held for 0 ms (no destination).
#[test]
fn a_workspace_chosen_because_the_recorded_one_is_gone_has_held_for_nothing() {
    let (a, b) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let named = |id: uuid::Uuid, name: &str| WorkspaceRef {
        id,
        name: name.into(),
    };
    let known = vec![named(a, "A"), named(b, "B")];
    let target = |workspace: uuid::Uuid| koru_agent_wire::ClipTarget {
        profile: uuid::Uuid::new_v4().to_string(),
        workspace: workspace.to_string(),
        workspace_name: "as the Agent knew it".into(),
        settled_for_ms: 90_000,
    };
    let newest = || Ok::<_, ()>(Some(named(b, "B")));
    let never = || -> Result<Option<WorkspaceRef>, ()> { panic!("not asked") };

    // Still listed: the Agent's figure, and the catalog's name.
    assert_eq!(
        front_of(Some(&target(a)), &known, never),
        Ok(Some((named(a, "A"), 90_000)))
    );
    // Gone from the catalog, or no record at all: the newest, at 0.
    let gone = target(uuid::Uuid::new_v4());
    assert_eq!(
        front_of(Some(&gone), &known, newest),
        Ok(Some((named(b, "B"), 0)))
    );
    assert_eq!(front_of(None, &known, newest), Ok(Some((named(b, "B"), 0))));
    // No workspace at all: none, and nothing asked.
    assert_eq!(front_of(Some(&gone), &[], never), Ok(None));
    // The fallback could not be read: that answer, not a guess.
    assert_eq!(
        front_of(None, &known, || Err::<Option<WorkspaceRef>, _>(())),
        Err(())
    );
}
