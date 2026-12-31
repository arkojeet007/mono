// SPDX-License-Identifier: MPL-2.0

//! PLAN, Increment 4, *Cost*, retained at sign-off: **D44's first save into a
//! Store of 200 workspaces.** Creating Web clips makes the Store look in
//! every other workspace's list for it (D44), so the first save into a
//! workspace pays for opening the others. Measured once cold (a Store just
//! reopened, as after a restart) and once warm (the next first save).
//!
//! Ignored in the ordinary run for their time; run with
//! `cargo test -p koru-store-sqlite --lib web_clip::cost -- --ignored --nocapture`,
//! and with `--features disk-tests` and the isolated `KORU_ROOT` for real
//! files. The numbers go to EXECUTION.md.

use std::time::{Duration, Instant};

use super::*;

const WORKSPACES: usize = 200;
const PAGES: usize = 20;

macro_rules! measure {
    ($store:expr, $reopen:expr, $label:expr) => {{
        let mut store = $store;
        let owner = store
            .create_profile("Owner", None, None, Locale::default(), when(0))
            .unwrap()
            .id;
        let mut workspaces = Vec::new();
        for n in 0..WORKSPACES {
            let workspace = store
                .create_workspace(owner, &format!("W{n}"), when(0))
                .unwrap()
                .id;
            for _ in 0..PAGES {
                store
                    .create_document(workspace, "Page", "page", None, None, when(1))
                    .unwrap();
            }
            workspaces.push(workspace);
        }
        drop(store);
        let mut store = $reopen();
        let mut first_save = |workspace: WorkspaceId| -> Duration {
            let web_clips = DocumentId::new();
            let pair = vec![
                entry(web_clips, "Web clips", None, "web clips"),
                entry(DocumentId::new(), "Clip", Some(web_clips), "clip"),
            ];
            let started = Instant::now();
            let (outcomes, _) = store
                .import_documents_with(workspace, pair, BatchImportMode::Together, when(2))
                .unwrap();
            let took = started.elapsed();
            assert!(outcomes.iter().all(|outcome| outcome.is_ok()));
            took
        };
        let cold = first_save(workspaces[0]);
        let warm = first_save(workspaces[1]);
        println!(
            "COST first save ({}): {WORKSPACES} workspaces of {PAGES} pages; \
             cold (Store just reopened) {cold:?}; warm (next first save) {warm:?}",
            $label
        );
    }};
}

#[test]
#[ignore = "a measurement; run on purpose"]
fn d44_first_save_into_a_store_of_200_workspaces_in_memory() {
    let backend = Memory(Rc::new(SqliteBackend::in_memory()));
    let catalog = koru_sqlite::MemoryName::fresh("web-clip-cost");
    let _control = koru_sqlite::open_memory(&catalog).unwrap();
    let open = || {
        Store::open(
            SqliteCatalog::in_named_memory(&catalog).unwrap(),
            backend.clone(),
        )
        .unwrap()
    };
    measure!(open(), open, "in memory");
}

#[cfg(feature = "disk-tests")]
#[test]
#[ignore = "a measurement; run on purpose"]
fn d44_first_save_into_a_store_of_200_workspaces_on_disk() {
    let root = std::path::PathBuf::from(
        std::env::var_os("KORU_ROOT").expect("isolated KORU_ROOT required"),
    );
    assert!(root.is_absolute());
    assert_eq!(root.file_name().unwrap(), "web-clip-test-root");
    assert_eq!(root.parent().unwrap().file_name().unwrap(), "target");
    std::fs::create_dir_all(&root).unwrap();
    let root = tempfile::tempdir_in(root).unwrap();
    let catalog = root.path().join("catalog.db");
    let open = || {
        Store::open(
            SqliteCatalog::open(&catalog).unwrap(),
            SqliteBackend::new(root.path()),
        )
        .unwrap()
    };
    measure!(open(), open, "on disk");
}
