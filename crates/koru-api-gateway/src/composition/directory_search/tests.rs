// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_api_gateway_core::directory_roots::DirectoryIndexFile;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct FakeFs {
    listings: Mutex<HashMap<DirectoryPath, Vec<DirectoryEntry>>>,
    bodies: Mutex<HashMap<DirectoryPath, Vec<u8>>>,
    hidden: Mutex<HashSet<DirectoryPath>>,
    unavailable: AtomicBool,
    listing_calls: AtomicUsize,
    after_read: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    after_revision: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    identities: Mutex<HashMap<DirectoryPath, String>>,
    listed_paths: Mutex<Vec<DirectoryPath>>,
    aliases: Mutex<HashMap<DirectoryPath, DirectoryPath>>,
}
fn relative(path: &str) -> DirectoryPath {
    DirectoryPath::from_path(Path::new(path))
}
impl FakeFs {
    fn add(&self, path: &str, kind: DirectoryEntryKind, local: bool, body: &str) {
        self.identities
            .lock()
            .unwrap()
            .insert(relative(path), format!("object:{path}"));
        let native = Path::new(path);
        let parent = DirectoryPath::from_path(native.parent().unwrap_or(Path::new("")));
        self.listings
            .lock()
            .unwrap()
            .entry(parent)
            .or_default()
            .push(DirectoryEntry {
                relative: relative(path),
                name: native.file_name().unwrap().to_string_lossy().into_owned(),
                kind,
                bytes: body.len() as u64,
                locally_available: local,
                modified_ms: None,
            });
        if kind == DirectoryEntryKind::Directory && local {
            self.listings
                .lock()
                .unwrap()
                .entry(relative(path))
                .or_default();
        }
        if kind == DirectoryEntryKind::File {
            self.bodies
                .lock()
                .unwrap()
                .insert(relative(path), body.as_bytes().to_vec());
        }
    }
}
impl DirectoryFs for FakeFs {
    fn inspect_entry(
        &self,
        root: &DirectoryRoot,
        path: &DirectoryPath,
    ) -> DirectoryResult<DirectoryEntryInfo> {
        let mut canonical = path.clone();
        if let DirectoryPath::WindowsWide(units) = &mut canonical {
            for unit in units {
                if *unit == 92 {
                    *unit = 47;
                }
            }
        }
        let path = &canonical;
        self.external_path(root, path)?;
        let entry = self
            .listings
            .lock()
            .unwrap()
            .values()
            .flatten()
            .find(|entry| entry.relative == *path)
            .cloned()
            .ok_or_else(|| DirectoryError::new("not_found", "fixture"))?;
        let identity = self.identities.lock().unwrap().get(path).cloned().unwrap();
        Ok(DirectoryEntryInfo { entry, identity })
    }
    fn external_path(
        &self,
        _: &DirectoryRoot,
        path: &DirectoryPath,
    ) -> DirectoryResult<DirectoryPath> {
        if self.unavailable.load(Ordering::Relaxed) || self.hidden.lock().unwrap().contains(path) {
            return Err(DirectoryError::new("not_found", "fixture"));
        }
        if let Some(canonical) = self.aliases.lock().unwrap().get(path) {
            return Ok(canonical.clone());
        }
        if path == &relative("")
            || self
                .listings
                .lock()
                .unwrap()
                .values()
                .flatten()
                .any(|entry| entry.relative == *path)
        {
            Ok(path.clone())
        } else {
            Err(DirectoryError::new("not_found", "fixture"))
        }
    }
    fn identify(
        &self,
        _: &DirectoryPath,
    ) -> DirectoryResult<(DirectoryPath, DirectoryRootIdentity)> {
        panic!("not needed")
    }
    fn resolve(
        &self,
        _: &DirectoryPath,
        _: &[DirectoryRootState],
    ) -> DirectoryResult<ResolvedDirectory> {
        panic!("not needed")
    }
    fn entries(
        &self,
        root: &DirectoryRoot,
        path: &DirectoryPath,
    ) -> DirectoryResult<DirectoryListing> {
        self.listing_calls.fetch_add(1, Ordering::Relaxed);
        self.listed_paths.lock().unwrap().push(path.clone());
        self.external_path(root, path)?;
        self.listings
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .map(|entries| DirectoryListing {
                entries: entries
                    .into_iter()
                    .filter(|entry| !self.hidden.lock().unwrap().contains(&entry.relative))
                    .collect(),
            })
            .ok_or_else(|| DirectoryError::new("directory_unavailable", "fixture"))
    }
    fn read_file(&self, _: &DirectoryRoot, _: &DirectoryPath) -> DirectoryResult<DirectoryFile> {
        panic!("explicit reader must never run")
    }
    fn read_index_text(
        &self,
        root: &DirectoryRoot,
        path: &DirectoryPath,
    ) -> DirectoryResult<Option<DirectoryIndexFile>> {
        self.external_path(root, path)?;
        let observed = self
            .bodies
            .lock()
            .unwrap()
            .get(path)
            .map(|bytes| DirectoryIndexFile {
                bytes: bytes.clone(),
                revision: blake3::hash(bytes).to_hex().to_string(),
            });
        let callback = self.after_read.lock().unwrap().clone();
        if let Some(callback) = callback {
            callback();
        }
        Ok(observed)
    }
    fn index_revision(
        &self,
        root: &DirectoryRoot,
        path: &DirectoryPath,
    ) -> DirectoryResult<String> {
        self.external_path(root, path)?;
        if !self
            .listings
            .lock()
            .unwrap()
            .values()
            .flatten()
            .any(|entry| {
                entry.relative == *path
                    && entry.locally_available
                    && entry.kind == DirectoryEntryKind::File
            })
        {
            return Err(DirectoryError::new("directory_unavailable", "fixture"));
        }
        let revision = self
            .bodies
            .lock()
            .unwrap()
            .get(path)
            .map(|bytes| blake3::hash(bytes).to_hex().to_string())
            .ok_or_else(|| DirectoryError::new("not_found", "fixture"))?;
        let callback = self.after_revision.lock().unwrap().clone();
        if let Some(callback) = callback {
            callback();
        }
        Ok(revision)
    }
}
fn setup() -> (
    DirectorySearchService,
    Arc<FakeFs>,
    DirectoryRoot,
    RootLookup,
) {
    let fs = Arc::new(FakeFs::default());
    fs.listings.lock().unwrap().insert(relative(""), Vec::new());
    let (writer, reader) =
        index::DirectoryIndex::pair_in_memory(&koru_sqlite::MemoryName::fresh("directory-worker"))
            .unwrap();
    let service = DirectorySearchService {
        shared: Arc::new(Shared {
            db: Mutex::new(writer),
            reader: Mutex::new(reader),
            database_path: None,
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            fs: fs.clone(),
        }),
    };
    let root = DirectoryRoot {
        id: DirectoryRootId::new(),
        workspace: WorkspaceId::new(),
        path: relative("fixture-root"),
        identity: DirectoryRootIdentity {
            object_key: "fixture-object".into(),
            ancestor_keys: Vec::new(),
        },
        position: 0,
        blocked_by: None,
        mcp_access: Default::default(),
    };
    let lookup_root = root.clone();
    let lookup: RootLookup = Arc::new(move |id| {
        if id == lookup_root.id {
            Ok(lookup_root.clone())
        } else {
            Err(DirectoryError::new("directory_root_unavailable", "fixture"))
        }
    });
    service.reconcile(snapshot(&root)).unwrap();
    (service, fs, root, lookup)
}
fn snapshot(root: &DirectoryRoot) -> DirectoryRootsSnapshot {
    DirectoryRootsSnapshot {
        revision: 1,
        roots: vec![DirectoryRootState {
            root: root.clone(),
            status: DirectoryRootStatus::Active,
        }],
    }
}
fn drain(service: &DirectorySearchService) {
    loop {
        let job = {
            let mut queue = service.shared.queue.lock().unwrap();
            let Some(id) = queue.order.pop_front() else {
                break;
            };
            let job = queue.jobs.remove(&id).unwrap();
            queue.running.insert(id);
            queue.running_work.insert(id, job.work.clone());
            job
        };
        service.shared.perform(job);
    }
}

#[path = "tests/renames.rs"]
mod rename_tests;

#[cfg(windows)]
#[test]
fn slash_observation_matches_canonical_windows_entry_and_missing_alias_evicts_it() {
    let (service, fs, root, lookup) = setup();
    fs.add("folder", DirectoryEntryKind::Directory, true, "");
    fs.add("folder\\file.txt", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.bodies
        .lock()
        .unwrap()
        .insert(relative("folder\\file.txt"), b"updated needle".to_vec());
    service.observe(
        root.clone(),
        vec![relative("folder/file.txt")],
        lookup.clone(),
    );
    drain(&service);
    assert_eq!(
        query(&service, &root, lookup.clone(), "updated").hits.len(),
        1
    );
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Ready
    );
    fs.listings
        .lock()
        .unwrap()
        .get_mut(&relative("folder"))
        .unwrap()
        .clear();
    service.observe(root.clone(), vec![relative("folder/file.txt")], lookup);
    drain(&service);
    assert!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .query(root.workspace, "updated", 10)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn unmatched_existing_spelling_is_incomplete_not_a_deletion_signal() {
    let (service, fs, root, lookup) = setup();
    fs.add("Exact.txt", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.aliases
        .lock()
        .unwrap()
        .insert(relative("exact.txt"), relative("Exact.txt"));
    service.observe(root.clone(), vec![relative("exact.txt")], lookup.clone());
    drain(&service);
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Failed
    );
    assert_eq!(query(&service, &root, lookup, "needle").hits.len(), 1);
    assert_eq!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        1
    );
}

#[test]
fn canonical_metadata_address_resolves_alias_without_casefold_or_second_listing() {
    let (service, fs, mut root, _) = setup();
    let base = if cfg!(windows) {
        Path::new("C:/fixture")
    } else {
        Path::new("/fixture")
    };
    root.path = DirectoryPath::from_path(base);
    let current = root.clone();
    let lookup: RootLookup = Arc::new(move |_| Ok(current.clone()));
    service.reconcile(snapshot(&root)).unwrap();
    fs.add("Exact.txt", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.aliases.lock().unwrap().insert(
        relative("exact.txt"),
        DirectoryPath::from_path(&base.join("Exact.txt")),
    );
    fs.bodies
        .lock()
        .unwrap()
        .insert(relative("Exact.txt"), b"updated needle".to_vec());
    fs.listing_calls.store(0, Ordering::Relaxed);
    service.observe(root.clone(), vec![relative("exact.txt")], lookup.clone());
    drain(&service);
    assert_eq!(fs.listing_calls.load(Ordering::Relaxed), 1);
    let page = query(&service, &root, lookup, "updated");
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].target.relative, relative("Exact.txt"));
    assert_eq!(page.roots[0].phase, DirectoryIndexPhase::Ready);
    assert_eq!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        1
    );
}
fn query(
    service: &DirectorySearchService,
    root: &DirectoryRoot,
    lookup: RootLookup,
    text: &str,
) -> DirectorySearchPage {
    service
        .query(
            snapshot(root),
            DirectorySearchQuery {
                workspace: root.workspace,
                query: text.into(),
                offset: 0,
                limit: 50,
            },
            lookup,
        )
        .unwrap()
}

#[test]
fn full_scan_indexes_body_names_and_nested_files_without_explicit_reads() {
    let (service, fs, root, lookup) = setup();
    fs.add("folder", DirectoryEntryKind::Directory, true, "");
    fs.add("folder/note", DirectoryEntryKind::File, true, "body needle");
    fs.add("binary", DirectoryEntryKind::File, false, "not read");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    let page = query(&service, &root, lookup.clone(), "needle");
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].matched_field, DirectoryMatchedField::Contents);
    assert_eq!(query(&service, &root, lookup, "binary").hits.len(), 1);
    assert_eq!(page.roots[0].phase, DirectoryIndexPhase::Ready);
}
#[test]
fn unavailable_child_publishes_siblings_and_names_without_deleting_unseen_rows() {
    let (service, fs, root, lookup) = setup();
    fs.add("old", DirectoryEntryKind::File, true, "old body");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.listings
        .lock()
        .unwrap()
        .get_mut(&relative(""))
        .unwrap()
        .clear();
    fs.add("cloud", DirectoryEntryKind::Directory, false, "");
    fs.add("new", DirectoryEntryKind::File, true, "new body");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    assert_eq!(query(&service, &root, lookup.clone(), "new").hits.len(), 1);
    assert_eq!(query(&service, &root, lookup, "cloud").hits.len(), 1);
    let db = service.shared.db.lock().unwrap();
    assert_eq!(db.query(root.workspace, "old", 10).unwrap().hits.len(), 1);
    assert!(db.progress(root.workspace).unwrap()[0].incomplete);
}
#[test]
fn missing_root_hides_retained_rows_but_missing_exact_file_is_evicted() {
    let (service, fs, root, lookup) = setup();
    fs.add("note", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.unavailable.store(true, Ordering::Relaxed);
    assert!(
        query(&service, &root, lookup.clone(), "note")
            .hits
            .is_empty()
    );
    assert_eq!(
        service
            .shared
            .db
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        1
    );
    fs.unavailable.store(false, Ordering::Relaxed);
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.hidden.lock().unwrap().insert(relative("note"));
    assert!(query(&service, &root, lookup, "note").hits.is_empty());
    assert_eq!(
        service
            .shared
            .db
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        0
    );
}
#[test]
fn same_revision_dormancy_cancels_queued_work_and_authoritative_lookup_blocks_rebinding() {
    let (service, fs, root, lookup) = setup();
    fs.add("note", DirectoryEntryKind::File, true, "secret");
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    let job = service
        .shared
        .queue
        .lock()
        .unwrap()
        .jobs
        .get(&root.id)
        .unwrap()
        .clone();
    let mut dormant = snapshot(&root);
    dormant.roots[0].status = DirectoryRootStatus::Dormant;
    service.reconcile(dormant).unwrap();
    service.shared.perform(job);
    assert_eq!(
        service
            .shared
            .db
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        0
    );
    let mut rebound = root.clone();
    rebound.workspace = WorkspaceId::new();
    let lookup: RootLookup = Arc::new(move |_| Ok(rebound.clone()));
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    drain(&service);
    assert_eq!(
        service
            .shared
            .db
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        0
    );
}
#[test]
fn repeated_observations_coalesce_and_a_folder_observation_does_not_recurse() {
    let (service, fs, root, lookup) = setup();
    fs.add("folder", DirectoryEntryKind::Directory, true, "");
    fs.add("folder/deep", DirectoryEntryKind::Directory, true, "");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.add("folder/visible", DirectoryEntryKind::File, true, "visible");
    fs.add(
        "folder/deep/unseen",
        DirectoryEntryKind::File,
        true,
        "unseen",
    );
    for _ in 0..20 {
        service.observe(root.clone(), vec![relative("folder")], lookup.clone());
    }
    assert_eq!(service.shared.queue.lock().unwrap().jobs.len(), 1);
    drain(&service);
    assert_eq!(
        query(&service, &root, lookup.clone(), "visible").hits.len(),
        1
    );
    assert!(query(&service, &root, lookup, "unseen").hits.is_empty());
}

#[test]
fn older_registry_snapshots_cannot_resurrect_removed_roots() {
    let (service, fs, root, lookup) = setup();
    fs.add("note", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    service
        .reconcile(DirectoryRootsSnapshot {
            revision: 2,
            roots: vec![],
        })
        .unwrap();
    service.reconcile(snapshot(&root)).unwrap();
    assert!(service.shared.queue.lock().unwrap().bindings.is_empty());
    assert!(query(&service, &root, lookup, "needle").hits.is_empty());
    assert_eq!(service.shared.db.lock().unwrap().stats().unwrap().roots, 0);
}

#[test]
fn refresh_supersedes_running_generation_and_upgrades_pending_observations() {
    let (service, fs, root, lookup) = setup();
    fs.add("note", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    let old = {
        let mut queue = service.shared.queue.lock().unwrap();
        queue.order.clear();
        queue.running.insert(root.id);
        queue.jobs.remove(&root.id).unwrap()
    };
    service.observe(root.clone(), vec![relative("note")], lookup.clone());
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    let queued = service
        .shared
        .queue
        .lock()
        .unwrap()
        .jobs
        .get(&root.id)
        .unwrap()
        .clone();
    assert!(matches!(queued.work, Work::Full));
    assert_ne!(old.version, queued.version);
    service.shared.perform(old);
    assert_eq!(
        service
            .shared
            .db
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        0
    );
    drain(&service);
    assert_eq!(
        service
            .shared
            .db
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        1
    );
}

#[test]
fn stale_job_cleanup_cannot_hide_a_new_binding_published_during_read() {
    let (service, fs, root, lookup) = setup();
    fs.add("old", DirectoryEntryKind::File, true, "old needle");
    let mut replacement = root.clone();
    replacement.workspace = WorkspaceId::new();
    let new_workspace = replacement.workspace;
    let shared = service.shared.clone();
    *fs.after_read.lock().unwrap() = Some(Arc::new(move || {
        let mut queue = shared.queue.lock().unwrap();
        *queue.versions.entry(replacement.id).or_default() += 1;
        queue.bindings.insert(
            replacement.id,
            DirectoryRootState {
                root: replacement.clone(),
                status: DirectoryRootStatus::Active,
            },
        );
        shared
            .db
            .lock()
            .unwrap()
            .upsert_entries(
                &spec(&replacement),
                &[index::Entry {
                    path: relative("new"),
                    name: "new".into(),
                    relative_label: "new".into(),
                    kind: index::EntryKind::File,
                    body: Some("new-owner".into()),
                    stamp: "new".into(),
                }],
            )
            .unwrap();
    }));
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    drain(&service);
    assert_eq!(
        service
            .shared
            .db
            .lock()
            .unwrap()
            .query(new_workspace, "new-owner", 10)
            .unwrap()
            .hits
            .len(),
        1
    );
}

#[test]
fn observation_overflow_stays_visible_until_explicit_refresh() {
    let (service, _, root, lookup) = setup();
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    service.observe(
        root.clone(),
        (0..MAX_OBSERVED_PATHS + 1)
            .map(|i| relative(&format!("path-{i}")))
            .collect(),
        lookup.clone(),
    );
    assert!(
        service
            .shared
            .queue
            .lock()
            .unwrap()
            .needs_refresh
            .contains(&root.id)
    );
    drain(&service);
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Failed
    );
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    drain(&service);
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Ready
    );
}

#[test]
fn body_hit_revision_checks_do_not_enumerate_parent_or_read_contents() {
    let (service, fs, root, lookup) = setup();
    for i in 0..80 {
        fs.add(
            &format!("file-{i}"),
            DirectoryEntryKind::File,
            true,
            "needle",
        );
    }
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.listing_calls.store(0, Ordering::Relaxed);
    let page = query(&service, &root, lookup, "needle");
    assert_eq!(page.hits.len(), 50);
    assert_eq!(fs.listing_calls.load(Ordering::Relaxed), 0);
}

#[test]
fn old_stats_captured_before_completion_cannot_return_ready() {
    let (service, fs, root, lookup) = setup();
    fs.add("file", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    let (statuses, old) = service
        .data_with_status(root.workspace, || {
            let old = service.shared.reader.lock().unwrap().stats().unwrap();
            drain(&service);
            Ok(old)
        })
        .unwrap();
    assert_eq!(old.published_entries, 0);
    assert_eq!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        1
    );
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Ready
    );
    assert_eq!(statuses[0].phase, DirectoryIndexPhase::Indexing);
}

#[test]
fn old_hits_captured_before_completion_cannot_return_ready() {
    let (service, fs, root, lookup) = setup();
    fs.add("file", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    let (statuses, old) = service
        .data_with_status(root.workspace, || {
            let old = service
                .shared
                .reader
                .lock()
                .unwrap()
                .query_page(root.workspace, "needle", 0, 50)
                .unwrap();
            drain(&service);
            Ok(old)
        })
        .unwrap();
    assert!(old.hits.is_empty());
    assert_eq!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .query(root.workspace, "needle", 50)
            .unwrap()
            .hits
            .len(),
        1
    );
    assert_eq!(statuses[0].phase, DirectoryIndexPhase::Indexing);
}

#[test]
fn same_version_token_eviction_finishes_failed_instead_of_indexing_forever() {
    let (service, fs, root, lookup) = setup();
    fs.add("file", DirectoryEntryKind::File, true, "needle");
    let shared = service.shared.clone();
    let id = root.id;
    *fs.after_read.lock().unwrap() = Some(Arc::new(move || {
        shared
            .db
            .lock()
            .unwrap()
            .remove_entries(id, &[relative("file")])
            .unwrap();
    }));
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    drain(&service);
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Failed
    );
    assert!(service.shared.queue.lock().unwrap().jobs.is_empty());
    assert_eq!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        0
    );
}

#[test]
fn replacing_body_after_read_prevents_old_body_publication() {
    let (service, fs, root, lookup) = setup();
    fs.add("file", DirectoryEntryKind::File, true, "old needle");
    let weak = Arc::downgrade(&fs);
    *fs.after_read.lock().unwrap() = Some(Arc::new(move || {
        weak.upgrade()
            .unwrap()
            .bodies
            .lock()
            .unwrap()
            .insert(relative("file"), b"new body".to_vec());
    }));
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    drain(&service);
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Failed
    );
    assert!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .query(root.workspace, "needle", 50)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn changed_body_hit_is_hidden_without_evicting_a_running_scan() {
    let (service, fs, root, lookup) = setup();
    fs.add("file", DirectoryEntryKind::File, true, "old needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    let token = service
        .shared
        .db
        .lock()
        .unwrap()
        .begin_scan(&spec(&root))
        .unwrap();
    fs.bodies
        .lock()
        .unwrap()
        .insert(relative("file"), b"new body".to_vec());
    let page = query(&service, &root, lookup, "needle");
    assert!(page.hits.is_empty());
    assert_eq!(page.roots[0].phase, DirectoryIndexPhase::Failed);
    assert!(
        service
            .shared
            .db
            .lock()
            .unwrap()
            .token_is_current(&token)
            .unwrap()
    );
}

#[test]
fn replacing_body_after_staging_is_caught_by_final_revision_check() {
    let (service, fs, root, lookup) = setup();
    fs.add("file", DirectoryEntryKind::File, true, "old needle");
    let weak = Arc::downgrade(&fs);
    *fs.after_revision.lock().unwrap() = Some(Arc::new(move || {
        weak.upgrade()
            .unwrap()
            .bodies
            .lock()
            .unwrap()
            .insert(relative("file"), b"new body".to_vec());
    }));
    service
        .refresh(snapshot(&root), root.workspace, lookup)
        .unwrap();
    drain(&service);
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Failed
    );
    assert_eq!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .stats()
            .unwrap()
            .published_entries,
        0
    );
}

#[test]
fn empty_query_page_degrades_ready_when_root_is_unavailable() {
    let (service, fs, root, lookup) = setup();
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    fs.unavailable.store(true, Ordering::Relaxed);
    let page = query(&service, &root, lookup, "nothing");
    assert!(page.hits.is_empty());
    assert_eq!(page.roots[0].phase, DirectoryIndexPhase::Unavailable);
}

#[test]
fn read_before_catalog_list_reports_queued_initial_scan_before_database_registration() {
    let (service, _, root, lookup) = setup();
    service
        .reconcile(DirectoryRootsSnapshot {
            revision: 2,
            roots: vec![],
        })
        .unwrap();
    service.observe(root.clone(), vec![relative("file")], lookup);
    assert_eq!(service.shared.db.lock().unwrap().stats().unwrap().roots, 0);
    let statuses = service.statuses(root.workspace).unwrap();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].phase, DirectoryIndexPhase::Indexing);
}
