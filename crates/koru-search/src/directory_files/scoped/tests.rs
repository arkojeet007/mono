// SPDX-License-Identifier: MPL-2.0
use super::*;

fn path(value: &str) -> DirectoryPath {
    DirectoryPath::UnixBytes(value.as_bytes().to_vec())
}
fn entry(value: &str) -> Entry {
    Entry {
        path: path(value),
        name: value.rsplit('/').next().unwrap().into(),
        relative_label: value.into(),
        kind: EntryKind::File,
        body: Some("needle".into()),
        stamp: "r1".into(),
    }
}
fn root() -> RootSpec {
    RootSpec {
        root: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        identity: "object".into(),
        label: "root".into(),
    }
}
fn initial(db: &DirectoryIndex, root: &RootSpec, entries: &[Entry]) {
    let token = db.begin_scan(root).unwrap();
    db.stage(&token, entries).unwrap();
    db.complete_scan(&token).unwrap();
}

#[test]
fn scoped_publication_preserves_unrelated_rows_and_component_neighbors() {
    let db = DirectoryIndex::in_memory().unwrap();
    let root = root();
    initial(
        &db,
        &root,
        &[
            entry("old/a"),
            entry("older/b"),
            entry("sibling/c"),
            entry("new/stale"),
        ],
    );
    let token = db.begin_scan(&root).unwrap();
    db.stage(&token, &[entry("new/a")]).unwrap();
    assert!(
        db.complete_scoped_scan(&token, &[path("old")], &[(path("new"), true)])
            .unwrap()
    );
    let hits = db.query(root.workspace, "needle", 20).unwrap().hits;
    assert_eq!(hits.len(), 3);
    assert!(hits.iter().any(|hit| hit.path == path("older/b")));
    assert!(hits.iter().any(|hit| hit.path == path("sibling/c")));
    assert!(hits.iter().any(|hit| hit.path == path("new/a")));
    assert!(!db.progress(root.workspace).unwrap()[0].incomplete);
}

#[test]
fn partial_subtree_keeps_unseen_destination_but_retires_known_source() {
    let db = DirectoryIndex::in_memory().unwrap();
    let root = root();
    initial(
        &db,
        &root,
        &[entry("old/a"), entry("new/unseen"), entry("sibling/c")],
    );
    let token = db.begin_scan(&root).unwrap();
    db.stage(&token, &[entry("new/a")]).unwrap();
    db.complete_scoped_scan(&token, &[path("old")], &[(path("new"), false)])
        .unwrap();
    let hits = db.query(root.workspace, "needle", 20).unwrap().hits;
    assert_eq!(hits.len(), 3);
    assert!(hits.iter().any(|hit| hit.path == path("new/unseen")));
    assert!(db.progress(root.workspace).unwrap()[0].incomplete);
    let token = db.begin_scan(&root).unwrap();
    db.stage(&token, &[entry("third/a")]).unwrap();
    db.complete_scoped_scan(&token, &[path("new")], &[(path("third"), true)])
        .unwrap();
    assert!(
        db.progress(root.workspace).unwrap()[0].incomplete,
        "local success cannot complete prior whole-root work"
    );
}

#[test]
fn first_local_scan_stays_incomplete_and_stale_or_escaping_stage_cannot_publish() {
    let db = DirectoryIndex::in_memory().unwrap();
    let root = root();
    let stale = db.begin_scan(&root).unwrap();
    let token = db.begin_scan(&root).unwrap();
    assert!(
        !db.complete_scoped_scan(&stale, &[path("old")], &[(path("new"), true)])
            .unwrap()
    );
    db.stage(&token, &[entry("escape")]).unwrap();
    assert!(
        db.complete_scoped_scan(&token, &[path("old")], &[(path("new"), true)])
            .is_err()
    );
    assert_eq!(db.stats().unwrap().published_entries, 0);
    db.cancel_scan(&token).unwrap();
    let token = db.begin_scan(&root).unwrap();
    db.stage(&token, &[entry("new/a")]).unwrap();
    db.complete_scoped_scan(&token, &[path("old")], &[(path("new"), true)])
        .unwrap();
    assert!(db.progress(root.workspace).unwrap()[0].incomplete);
}

#[test]
fn prefixes_are_lossless_component_scoped_and_platform_specific() {
    assert!(path_within(&path("a/%_/日"), &path("a")).unwrap());
    assert!(!path_within(&path("ab/file"), &path("a")).unwrap());
    assert_eq!(
        replace_prefix(&path("a/%_/日"), &path("a"), &path("b")).unwrap(),
        Some(path("b/%_/日"))
    );
    let w = |units: &[u16]| DirectoryPath::WindowsWide(units.to_vec());
    assert_eq!(
        replace_prefix(&w(&[97, 47, 0xd800]), &w(&[97]), &w(&[98])).unwrap(),
        Some(w(&[98, 92, 0xd800]))
    );
    assert!(!path_within(&w(&[97, 92, 98]), &path("a")).unwrap());
    assert!(path_within(&path("a/../b"), &path("a")).is_err());
}
