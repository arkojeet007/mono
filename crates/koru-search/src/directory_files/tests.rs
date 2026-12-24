// SPDX-License-Identifier: MPL-2.0

use super::*;

fn root() -> RootSpec {
    RootSpec {
        root: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        identity: "volume:file".into(),
        label: "Notes".into(),
    }
}
fn entry(path: &str, body: Option<&str>) -> Entry {
    Entry {
        path: DirectoryPath::UnixBytes(path.as_bytes().to_vec()),
        name: path.rsplit('/').next().unwrap().into(),
        relative_label: path.into(),
        kind: EntryKind::File,
        body: body.map(str::to_owned),
        stamp: "observed-v1".into(),
    }
}
fn publish(index: &DirectoryIndex, root: &RootSpec, entries: &[Entry]) {
    let t = index.begin_scan(root).unwrap();
    assert!(index.stage(&t, entries).unwrap());
    assert!(index.complete_scan(&t).unwrap());
}

#[test]
fn incomplete_cancelled_and_stale_scans_do_not_replace_published_rows() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    publish(&i, &r, &[entry("old.txt", Some("kept content"))]);
    let stale = i.begin_scan(&r).unwrap();
    i.stage(&stale, &[entry("partial.txt", None)]).unwrap();
    let q = i.query(r.workspace, "kept", 10).unwrap();
    assert_eq!(q.hits.len(), 1);
    assert!(q.roots[0].scanning);
    assert_eq!(q.roots[0].staged_entries, 1);
    assert!(i.query(r.workspace, "partial", 10).unwrap().hits.is_empty());
    let newest = i.begin_scan(&r).unwrap();
    assert!(!i.complete_scan(&stale).unwrap());
    assert!(!i.stage(&stale, &[entry("resurrect.txt", None)]).unwrap());
    assert!(i.cancel_scan(&newest).unwrap());
    assert_eq!(i.query(r.workspace, "kept", 10).unwrap().hits.len(), 1);
    let empty = i.begin_scan(&r).unwrap();
    assert!(i.complete_scan(&empty).unwrap());
    assert_eq!(i.stats().unwrap().published_entries, 0);
}

#[test]
fn authoritative_changes_cancel_pending_work_and_do_not_cross_workspaces() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    let other = root();
    publish(&i, &r, &[entry("old.txt", Some("private alpha"))]);
    publish(&i, &other, &[entry("other.txt", Some("private beta"))]);
    let stale = i.begin_scan(&r).unwrap();
    i.stage(&stale, &[entry("old.txt", Some("private alpha"))])
        .unwrap();
    i.remove_entries(r.root, &[entry("old.txt", None).path])
        .unwrap();
    assert!(!i.complete_scan(&stale).unwrap());
    assert!(i.query(r.workspace, "private", 10).unwrap().hits.is_empty());
    assert_eq!(
        i.query(other.workspace, "private", 10).unwrap().hits.len(),
        1
    );
    let pending = i.begin_scan(&r).unwrap();
    i.upsert_entries(&r, &[entry("new.txt", Some("new body"))])
        .unwrap();
    assert!(!i.complete_scan(&pending).unwrap());
    assert_eq!(i.query(r.workspace, "new", 10).unwrap().hits.len(), 1);
}

#[test]
fn unavailable_keeps_cache_hidden_and_rebinding_erases_it() {
    let i = DirectoryIndex::in_memory().unwrap();
    let mut r = root();
    publish(&i, &r, &[entry("note.txt", Some("durable source"))]);
    let t = i.begin_scan(&r).unwrap();
    i.set_unavailable(r.root).unwrap();
    assert!(!i.complete_scan(&t).unwrap());
    assert_eq!(i.stats().unwrap().published_entries, 1);
    assert!(i.query(r.workspace, "source", 10).unwrap().hits.is_empty());
    r.label = "Renamed".into();
    i.update_root(&r).unwrap();
    assert!(!i.progress(r.workspace).unwrap()[0].available);
    r.identity = "replacement-object".into();
    i.update_root(&r).unwrap();
    assert_eq!(i.stats().unwrap().published_entries, 0);
    publish(&i, &r, &[entry("new.txt", None)]);
    let stale = i.begin_scan(&r).unwrap();
    i.reconcile_roots(&[]).unwrap();
    assert!(!i.stage(&stale, &[]).unwrap());
    assert_eq!(i.stats().unwrap().roots, 0);
}

#[test]
fn metadata_changes_keep_bodies_and_names_paths_unicode_are_searchable() {
    let i = DirectoryIndex::in_memory().unwrap();
    let mut r = root();
    publish(
        &i,
        &r,
        &[
            entry("Équipe/README", Some("Un café délicieux. 日本語")),
            entry("diagram.bin", None),
        ],
    );
    assert_eq!(i.query(r.workspace, "cafe", 10).unwrap().hits.len(), 1);
    let p = i.query(r.workspace, "équipe", 10).unwrap();
    assert_eq!(p.hits[0].field, MatchedField::Path);
    assert_eq!(i.query(r.workspace, "日本語", 10).unwrap().hits.len(), 1);
    r.label = "Work".into();
    i.update_root(&r).unwrap();
    let p = i.query(r.workspace, "cafe", 10).unwrap();
    assert_eq!(p.hits[0].root_label, "Work");
    assert_eq!(
        &p.hits[0].snippet[p.hits[0].spans[0].start..p.hits[0].spans[0].end],
        "café"
    );
    assert_eq!(i.query(r.workspace, "diagram", 10).unwrap().hits.len(), 1);
}

#[test]
fn body_policy_never_indexes_binary_oversized_or_link_bodies() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    let mut link = entry("shortcut", Some("linksecret"));
    link.kind = EntryKind::Link;
    let big = entry("large", Some(&"x".repeat(MAX_BODY_BYTES + 1)));
    publish(&i, &r, &[entry("binary", Some("secret\0tail")), link, big]);
    assert_eq!(i.stats().unwrap().body_bytes, 0);
    assert!(
        i.query(r.workspace, "secret linksecret", 10)
            .unwrap()
            .hits
            .is_empty()
    );
    assert_eq!(i.query(r.workspace, "large", 10).unwrap().hits.len(), 1);
}

#[test]
fn lossless_paths_roundtrip_and_unsafe_paths_fail_atomically() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    let mut unix = entry("unix", None);
    unix.path = DirectoryPath::UnixBytes(vec![b'a', 255]);
    let mut windows = entry("windows", None);
    windows.path = DirectoryPath::WindowsWide(vec![0xd800, 98]);
    publish(&i, &r, &[unix.clone(), windows.clone()]);
    assert_eq!(
        i.query(r.workspace, "unix", 10).unwrap().hits[0].path,
        unix.path
    );
    assert_eq!(
        i.query(r.workspace, "windows", 10).unwrap().hits[0].path,
        windows.path
    );
    for path in [
        DirectoryPath::UnixBytes(b"../escape".to_vec()),
        DirectoryPath::WindowsWide("C:\\secret".encode_utf16().collect()),
        DirectoryPath::UnixBytes(b"/absolute".to_vec()),
    ] {
        let mut bad = entry("bad", None);
        bad.path = path;
        assert!(
            i.upsert_entries(&r, &[entry("must-not-insert", None), bad])
                .is_err()
        );
    }
    assert_eq!(i.stats().unwrap().published_entries, 2);
}

#[test]
fn query_limits_deduplicate_fragments_and_bound_snippets() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    let body = format!("needle {} distantneedle", "unicode café ".repeat(10000));
    publish(
        &i,
        &r,
        &[
            entry("needle-one", Some(&body)),
            entry("needle-two", Some("needle")),
        ],
    );
    let p = i.query(r.workspace, "needle", 1).unwrap();
    assert_eq!(p.hits.len(), 1);
    assert!(p.has_more);
    let p = i.query(r.workspace, "distantneedle", 1000).unwrap();
    assert_eq!(p.hits.len(), 1);
    assert!(p.hits[0].snippet.len() < 512);
    assert!(!p.hits[0].spans.is_empty());
    assert!(
        i.query(r.workspace, &"x".repeat(MAX_QUERY_BYTES + 1), 1)
            .is_err()
    );
    assert!(i.query(r.workspace, "\" OR *", 10).unwrap().hits.is_empty());
    assert_eq!(i.disk_stats().unwrap().database_bytes, 0);
}

#[test]
fn newer_or_foreign_databases_are_refused_before_mutation() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA user_version=2; CREATE TABLE sentinel(v);")
        .unwrap();
    assert!(matches!(
        DirectoryIndex::over(conn, None),
        Err(IndexError::IncompatibleSchema { found: 2 })
    ));
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE sentinel(v);").unwrap();
    assert!(matches!(
        DirectoryIndex::over(conn, None),
        Err(IndexError::ForeignDatabase)
    ));
}

#[test]
fn old_tokens_cannot_publish_into_a_rebuilt_cache() {
    let original = DirectoryIndex::in_memory().unwrap();
    let r = root();
    let old = original.begin_scan(&r).unwrap();
    drop(original);
    let rebuilt = DirectoryIndex::in_memory().unwrap();
    let current = rebuilt.begin_scan(&r).unwrap();
    assert_ne!(old, current);
    assert!(!rebuilt.stage(&old, &[entry("stale", None)]).unwrap());
    assert!(!rebuilt.complete_scan(&old).unwrap());
    assert!(rebuilt.complete_scan(&current).unwrap());
}

#[test]
fn separate_memory_reader_only_sees_completed_generations() {
    let name = koru_sqlite::MemoryName::fresh("directory-index");
    let (writer, reader) = DirectoryIndex::pair_in_memory(&name).unwrap();
    assert!(koru_sqlite::is_memory_only(&writer.conn).unwrap());
    assert!(koru_sqlite::is_memory_only(&reader.conn).unwrap());
    let r = root();
    publish(&writer, &r, &[entry("first", Some("retained"))]);
    let token = writer.begin_scan(&r).unwrap();
    writer
        .stage(&token, &[entry("second", Some("replacement"))])
        .unwrap();
    assert_eq!(
        reader
            .query(r.workspace, "retained", 10)
            .unwrap()
            .hits
            .len(),
        1
    );
    assert!(
        reader
            .query(r.workspace, "replacement", 10)
            .unwrap()
            .hits
            .is_empty()
    );
    writer.complete_scan(&token).unwrap();
    assert!(
        reader
            .query(r.workspace, "retained", 10)
            .unwrap()
            .hits
            .is_empty()
    );
    assert_eq!(
        reader
            .query(r.workspace, "replacement", 10)
            .unwrap()
            .hits
            .len(),
        1
    );
}

#[test]
fn exact_body_budget_is_searchable_and_results_page_without_duplicates() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    let mut body = " ".repeat(MAX_BODY_BYTES - 6);
    body.push_str("needle");
    publish(
        &i,
        &r,
        &[
            entry("one", Some(&body)),
            entry("two", Some("needle")),
            entry("three", Some("needle")),
        ],
    );
    assert_eq!(i.stats().unwrap().body_bytes, MAX_BODY_BYTES as u64 + 12);
    let p1 = i.query_page(r.workspace, "needle", 0, 2).unwrap();
    let p2 = i.query_page(r.workspace, "needle", 2, 2).unwrap();
    assert_eq!(p1.hits.len(), 2);
    assert!(p1.has_more);
    assert_eq!(p2.hits.len(), 1);
    assert!(!p2.has_more);
    assert!(p1.hits.iter().all(|h| h.path != p2.hits[0].path));
    assert!(
        p1.hits
            .iter()
            .chain(p2.hits.iter())
            .all(|h| !h.spans.is_empty() && h.snippet.len() < 512)
    );
}

#[test]
fn reconciliation_keeps_unchanged_root_and_new_workspace_cannot_see_old_rows() {
    let i = DirectoryIndex::in_memory().unwrap();
    let mut r = root();
    let removed = root();
    publish(&i, &r, &[entry("keep", Some("retained content"))]);
    publish(&i, &removed, &[entry("remove", None)]);
    r.label = "New label".into();
    i.reconcile_roots(std::slice::from_ref(&r)).unwrap();
    assert_eq!(i.stats().unwrap().roots, 1);
    assert_eq!(
        i.query(r.workspace, "content", 10).unwrap().hits[0].root_label,
        "New label"
    );
    let old_workspace = r.workspace;
    r.workspace = WorkspaceId::new();
    i.update_root(&r).unwrap();
    assert!(i.query(r.workspace, "content", 10).unwrap().hits.is_empty());
    assert!(i.progress(old_workspace).unwrap().is_empty());
}

#[test]
fn partial_publication_replaces_observed_entries_without_deleting_unseen_ones() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    publish(
        &i,
        &r,
        &[
            entry("unavailable/retained", Some("unseen")),
            entry("changed", Some("obsolete")),
        ],
    );
    let token = i.begin_scan(&r).unwrap();
    i.stage(
        &token,
        &[
            entry("changed", Some("current")),
            entry("new", Some("fresh")),
        ],
    )
    .unwrap();
    assert!(i.complete_partial_scan(&token).unwrap());
    assert!(!i.complete_partial_scan(&token).unwrap());
    assert_eq!(i.stats().unwrap().published_entries, 3);
    assert!(
        i.query(r.workspace, "obsolete", 10)
            .unwrap()
            .hits
            .is_empty()
    );
    assert_eq!(i.query(r.workspace, "unseen", 10).unwrap().hits.len(), 1);
    assert_eq!(i.query(r.workspace, "current", 10).unwrap().hits.len(), 1);
    assert!(i.progress(r.workspace).unwrap()[0].incomplete);
    publish(&i, &r, &[entry("changed", Some("current"))]);
    assert_eq!(i.stats().unwrap().published_entries, 1);
    assert!(!i.progress(r.workspace).unwrap()[0].incomplete);
}

#[test]
fn first_partial_scan_exposes_available_entries_and_staged_addresses_are_paged() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    let token = i.begin_scan(&r).unwrap();
    i.stage(&token, &[entry("b", None), entry("a", None)])
        .unwrap();
    assert_eq!(
        i.staged_paths(&token, 0, 1).unwrap().unwrap(),
        vec![entry("a", None).path]
    );
    assert_eq!(
        i.staged_paths(&token, 1, 1).unwrap().unwrap(),
        vec![entry("b", None).path]
    );
    assert!(i.staged_paths(&token, 2, 1).unwrap().unwrap().is_empty());
    i.complete_partial_scan(&token).unwrap();
    assert!(i.staged_paths(&token, 0, 1).unwrap().is_none());
    assert_eq!(i.query(r.workspace, "a", 10).unwrap().hits.len(), 1);
    assert!(i.progress(r.workspace).unwrap()[0].incomplete);
}

#[test]
fn batches_are_bounded_by_bytes_not_only_entry_count() {
    let i = DirectoryIndex::in_memory().unwrap();
    let r = root();
    let token = i.begin_scan(&r).unwrap();
    let entries = (0..4)
        .map(|n| entry(&format!("{n}"), Some(&"a".repeat(MAX_BODY_BYTES))))
        .collect::<Vec<_>>();
    assert!(i.stage(&token, &entries).is_err());
    assert!(i.token_is_current(&token).unwrap());
    assert_eq!(i.stats().unwrap().staged_entries, 0);
}

#[test]
fn staged_observation_pages_preserve_revisions_and_reject_superseded_tokens() {
    let index = DirectoryIndex::in_memory().unwrap();
    let root = root();
    let token = index.begin_scan(&root).unwrap();
    let mut first = entry("a", Some("body not returned by metadata paging"));
    first.stamp = "object-a:mtime-1:length-35".into();
    let mut second = entry("b", None);
    second.stamp = "object-b:mtime-2:length-0".into();
    index
        .stage(&token, &[second.clone(), first.clone()])
        .unwrap();
    assert_eq!(
        index.staged_observations(&token, 0, 1).unwrap(),
        Some(vec![(first.path.clone(), first.stamp)])
    );
    assert_eq!(
        index.staged_observations(&token, 1, 1).unwrap(),
        Some(vec![(second.path, second.stamp)])
    );
    assert_eq!(
        index.staged_observations(&token, 2, 1).unwrap(),
        Some(Vec::new())
    );
    assert_eq!(
        index.staged_paths(&token, 0, 1).unwrap(),
        Some(vec![first.path])
    );
    let _replacement = index.begin_scan(&root).unwrap();
    assert!(index.staged_observations(&token, 0, 256).unwrap().is_none());
}
