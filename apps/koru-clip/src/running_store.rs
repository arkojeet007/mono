// SPDX-License-Identifier: MPL-2.0

//! **TECHNICAL §19 item 18 on this Mac, against a running Store** (PLAN,
//! Increment 4): the chosen publication, sent by the helper's own ports
//! through the real gateway, with the Store's debug-only cut between the
//! bodies and the list commit (`KORU_DEBUG_CUT_IMPORT`).
//!
//! Ignored in every ordinary run. It needs a stack started on an isolated
//! root with `KORU_DEBUG_CUT_IMPORT=<root>/cut-import`, a Profile with at
//! least one workspace, and is run as
//! `KORU_ROOT=<root> cargo test -p koru-clip running_store -- --ignored --nocapture`.
//! It refuses any root that is not under the worktree's `.dev-data`.

use std::time::{Duration, Instant};

use clip::lookup::{Destination, Lookup, Row};
use clip::publish::{self, Outcome, STORE_CALL};
use koru_core::ids::{DocumentId, WorkspaceId, web_clips_document_id};

use crate::facts::{Placed, StoreFacts};
use crate::store::ClientStore;

fn isolated_root() -> std::path::PathBuf {
    let root = std::path::PathBuf::from(std::env::var_os("KORU_ROOT").expect("KORU_ROOT"));
    assert!(root.is_absolute());
    assert!(
        root.components()
            .any(|part| part.as_os_str() == ".dev-data"),
        "not an isolated root: {}",
        root.display()
    );
    root
}

fn connect(root: &std::path::Path) -> koru_api_client::Client {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match koru_api_client::Client::connect_by(
            koru_channel::segment(),
            Some(root),
            &[],
            Instant::now() + Duration::from_secs(5),
        ) {
            Ok(client) if client.store().workspaces().is_ok() => return client,
            _ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(250)),
            Ok(_) => panic!("the gateway answered and the Store did not"),
            Err(error) => panic!("no gateway on the root: {error:?}"),
        }
    }
}

fn capture(clip: uuid::Uuid, workspace: WorkspaceId) -> clip::assembly::Capture {
    let begin: clip::contract::Begin = serde_json::from_value(serde_json::json!({
        "clip_id": clip, "workspace_id": workspace.as_uuid(), "clicked_at": 1,
        "kind": "article", "url": "https://example.org/item-18",
        "title": "Item 18", "still_loading": false, "text_cut": false,
        "picture_count": 0
    }))
    .unwrap();
    clip::assembly::Capture {
        commit: clip::contract::Commit {
            clip_id: clip,
            sent: vec![],
            left_out: vec![],
            closed_early: false,
        },
        begin,
        markdown: "Words written for item 18.".into(),
        listed: Default::default(),
    }
}

struct Run {
    client: koru_api_client::Client,
}

impl Run {
    fn placed(&self) -> Vec<Placed> {
        self.client
            .store()
            .workspaces()
            .unwrap()
            .iter()
            .map(|w| Placed {
                workspace: WorkspaceId::from_uuid(w.id.as_uuid()),
                profile: w.owner.as_uuid(),
            })
            .collect()
    }

    fn publish(&self, workspace: WorkspaceId, clip: uuid::Uuid) -> Outcome {
        let reader: &koru_store_client::Client = &self.client.store();
        let facts = StoreFacts::new(reader, self.placed());
        let store = ClientStore {
            client: &self.client,
            pinned_port: self.client.store().discovery().port,
        };
        let lists = Lookup::new(&facts, Instant::now() + STORE_CALL);
        publish::publish(
            &store,
            &facts,
            &lists,
            workspace,
            &capture(clip, workspace),
            "Web clips",
        )
    }

    fn row(&self, clip: DocumentId, workspace: WorkspaceId) -> Row {
        let reader: &koru_store_client::Client = &self.client.store();
        let facts = StoreFacts::new(reader, self.placed());
        Lookup::new(&facts, Instant::now() + STORE_CALL).row(
            clip,
            Destination::Known(workspace),
            true,
        )
    }

    fn holds(&self, workspace: WorkspaceId, id: DocumentId) -> clip::lookup::Held {
        let reader: &koru_store_client::Client = &self.client.store();
        let facts = StoreFacts::new(reader, self.placed());
        clip::lookup::Facts::list(&facts, workspace)
            .expect("a verified read of the list")
            .held(id)
    }
}

fn store_ws(id: WorkspaceId) -> koru_store_core::ids::WorkspaceId {
    koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid())
}

fn store_doc(id: DocumentId) -> koru_store_core::ids::DocumentId {
    koru_store_core::ids::DocumentId::from_uuid(id.as_uuid())
}

#[test]
#[ignore = "needs a running stack on an isolated root"]
fn item_18_against_the_running_store() {
    use clip::lookup::Held;
    let root = isolated_root();
    let cut = root.join("cut-import");
    let run = Run {
        client: connect(&root),
    };
    let workspaces = run.client.store().workspaces().unwrap();
    assert!(!workspaces.is_empty(), "onboard the root first");
    let d = WorkspaceId::from_uuid(workspaces[0].id.as_uuid());
    let web_clips = web_clips_document_id(d, 0);
    assert_eq!(
        run.holds(d, web_clips),
        Held::No,
        "a root with no Web clips yet"
    );

    // P1 to P3: a cut-off publication, finished on the second call.
    let first = uuid::Uuid::new_v4();
    std::fs::write(&cut, b"").unwrap();
    let started = Instant::now();
    let outcome = run.publish(d, first);
    println!(
        "ITEM18 cut: outcome {outcome:?} after {:?}",
        started.elapsed()
    );
    assert_eq!(
        outcome,
        Outcome::Failed {
            code: clip::contract::Code::Unconfirmed,
            cause: None
        },
        "sent, and cut off before an answer"
    );
    assert!(!cut.exists(), "the Store's cut did not fire");
    let run = Run {
        client: connect(&root),
    };
    println!("ITEM18 restart: the gateway answered again");
    let first_id = DocumentId::from_uuid(first);
    assert_eq!(
        run.holds(d, web_clips),
        Held::No,
        "listed before the commit"
    );
    assert_eq!(run.holds(d, first_id), Held::No, "listed before the commit");
    let row = run.row(first_id, d);
    println!(
        "ITEM18 lookup after the cut: row {}",
        row.number(Destination::Known(d))
    );
    assert_eq!(
        row,
        Row::NotFound,
        "the leftover is a body with no entry and no location"
    );
    let outcome = run.publish(d, first);
    println!("ITEM18 second call: {outcome:?}");
    assert!(matches!(outcome, Outcome::Saved { .. }), "{outcome:?}");
    assert_eq!(run.holds(d, web_clips), Held::Yes { in_trash: false });
    assert_eq!(run.holds(d, first_id), Held::Yes { in_trash: false });
    assert_eq!(
        run.client
            .store()
            .locate_document(koru_store_core::ids::DocumentId::from_uuid(first))
            .unwrap()
            .workspace
            .as_uuid(),
        d.as_uuid(),
        "P3 includes the location"
    );
    assert_eq!(run.row(first_id, d), Row::Held { workspace: d });

    // P2 on a refusal: neither. A second workspace; a page listed in `D`;
    // a pair into the second naming that page as its clip is refused whole.
    let owner = workspaces[0].owner;
    let b = WorkspaceId::from_uuid(
        run.client
            .store()
            .create_workspace(owner, "Item 18 B")
            .expect("a second workspace")
            .id
            .as_uuid(),
    );
    let outcome = run.publish(b, first);
    println!("ITEM18 refused whole: {outcome:?}");
    assert_eq!(
        outcome,
        Outcome::Replayed { workspace: d },
        "read back where it is"
    );
    assert_eq!(
        run.holds(b, web_clips_document_id(b, 0)),
        Held::No,
        "Web clips listed without its clip"
    );

    // P5: an id named by a purge event is refused, and looked up as row 4.
    let purged = uuid::Uuid::new_v4();
    let system = loro::LoroDoc::new();
    system
        .get_map("pages")
        .ensure_mergeable_map("purged")
        .unwrap()
        .ensure_mergeable_map(&koru_store_core::ids::DocumentId::from_uuid(purged).to_storage())
        .unwrap()
        .insert("event", "removed")
        .unwrap();
    system.commit();
    run.client
        .store()
        .import_document(
            store_ws(d),
            "",
            "koru-system",
            system.export(loro::ExportMode::snapshot()).unwrap(),
        )
        .expect("a system document with a purge event");
    let purged_id = DocumentId::from_uuid(purged);
    assert_eq!(run.row(purged_id, d), Row::RemovedForGood);
    let outcome = run.publish(d, purged);
    println!("ITEM18 purged id: {outcome:?}");
    assert!(
        matches!(
            outcome,
            Outcome::Failed {
                code: clip::contract::Code::WriteFailed,
                ..
            }
        ),
        "{outcome:?}"
    );
    assert_eq!(run.holds(d, purged_id), Held::No);
    println!("ITEM18 done");
}

/// **S2 by hand, the step the window's pointer takes** (PLAN Increment 5):
/// put a root's Web clips in Trash with the Store's own
/// `trash_document_entry`, the function behind a window's *Move to trash*
/// once the list change reaches the Store. **Only with the stack stopped**:
/// it opens the root's Store files directly. Run as
/// `KORU_ROOT=<root> cargo test -p koru-clip trash_web_clips -- --ignored --nocapture`,
/// then start the root again. Ignored in every ordinary run.
#[test]
#[ignore = "opens a stopped root's Store; run by hand for S2"]
fn trash_web_clips_in_a_stopped_root() {
    use koru_store_core::Timestamp;
    use koru_store_core::service::Store;
    use koru_store_sqlite::{SqliteBackend, SqliteCatalog};

    let store_dir = isolated_root().join("store");
    let catalog = store_dir.join("catalog.db");
    assert!(catalog.exists(), "no Store at {}", store_dir.display());
    let mut store = Store::open(
        SqliteCatalog::open(&catalog).unwrap(),
        SqliteBackend::new(&store_dir),
    )
    .unwrap();
    let workspaces = store.workspaces().unwrap();
    assert_eq!(workspaces.len(), 1, "one workspace expected");
    let workspace = workspaces[0].id;
    let web_clips = koru_store_core::ids::DocumentId::from_uuid(
        web_clips_document_id(WorkspaceId::from_uuid(workspace.as_uuid()), 0).as_uuid(),
    );
    store
        .trash_document_entry(workspace, web_clips, Timestamp::now(), None)
        .unwrap();
    let listed = store
        .documents(workspace)
        .unwrap()
        .into_iter()
        .find(|entry| entry.id == web_clips)
        .expect("Web clips listed");
    assert!(listed.trashed_at.is_some());
    println!(
        "S2 TRASH {} in {}",
        web_clips.to_storage(),
        workspace.to_storage()
    );
}

/// **S2's Trash step on a running stack, through the public Trash route**
/// (PLAN Increment 6). Not the route a window's *Move to trash* takes, but
/// with the window open and nothing stopped: put the root's only workspace's
/// listed Web clips (the first generation listed outside Trash) in Trash,
/// sent once to the running Store. Run as
/// `KORU_ROOT=<root> cargo test -p koru-clip trash_web_clips_through_the_route -- --ignored --nocapture`.
#[test]
#[ignore = "needs a running stack on an isolated root; run by hand for S2"]
fn trash_web_clips_through_the_route() {
    let root = isolated_root();
    let client = connect(&root);
    let workspaces = client.store().workspaces().unwrap();
    assert_eq!(workspaces.len(), 1, "one workspace expected");
    let workspace = WorkspaceId::from_uuid(workspaces[0].id.as_uuid());
    let listed = client.store().documents(workspaces[0].id).unwrap();
    let in_use = |id: DocumentId| {
        listed
            .iter()
            .any(|entry| entry.id == store_doc(id) && entry.trashed_at.is_none())
    };
    let web_clips = (0..1_000)
        .map(|generation| web_clips_document_id(workspace, generation))
        .find(|id| in_use(*id))
        .expect("a listed Web clips outside Trash");
    let pin = koru_store_client::Pin {
        port: client.store().discovery().port,
        deadline: Instant::now() + STORE_CALL,
    };
    let answer = client.trash_document_once(store_ws(workspace), store_doc(web_clips), pin);
    println!(
        "S2 TRASH THROUGH THE ROUTE {} in {}: {answer:?}",
        web_clips.as_uuid(),
        workspace.as_uuid()
    );
    answer.unwrap();
}
