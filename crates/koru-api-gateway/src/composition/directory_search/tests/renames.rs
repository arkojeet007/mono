// SPDX-License-Identifier: MPL-2.0
use super::*;

impl FakeFs {
    fn rename(
        &self,
        root: &DirectoryRoot,
        source: &str,
        destination: &str,
    ) -> DirectoryRenameResult {
        let source = relative(source);
        let destination = relative(destination);
        let map = |path: &DirectoryPath| {
            let mut mapped = index::replace_prefix(path, &source, &destination)
                .unwrap()
                .unwrap_or_else(|| path.clone());
            // Existing fake addresses use slash on both hosts. Native receipts
            // use canonical Windows separators; the pure prefix test covers it.
            if let DirectoryPath::WindowsWide(units) = &mut mapped {
                for unit in units {
                    if *unit == 92 {
                        *unit = 47;
                    }
                }
            }
            mapped
        };
        let old = std::mem::take(&mut *self.listings.lock().unwrap());
        let mut listings = HashMap::new();
        for (folder, entries) in old {
            let mapped_folder = if folder == relative("") {
                folder
            } else {
                map(&folder)
            };
            listings.insert(
                mapped_folder,
                entries
                    .into_iter()
                    .map(|mut entry| {
                        entry.relative = map(&entry.relative);
                        entry.name = entry
                            .relative
                            .to_path_buf()
                            .unwrap()
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .into();
                        entry
                    })
                    .collect(),
            );
        }
        *self.listings.lock().unwrap() = listings;
        let bodies = std::mem::take(&mut *self.bodies.lock().unwrap());
        *self.bodies.lock().unwrap() = bodies
            .into_iter()
            .map(|(path, body)| (map(&path), body))
            .collect();
        let identities = std::mem::take(&mut *self.identities.lock().unwrap());
        *self.identities.lock().unwrap() = identities
            .into_iter()
            .map(|(path, identity)| (map(&path), identity))
            .collect();
        DirectoryRenameResult {
            source: DirectoryTarget {
                root: root.id,
                relative: source,
            },
            entry: self.inspect_entry(root, &destination).unwrap(),
        }
    }
}
fn populated() -> (
    DirectorySearchService,
    Arc<FakeFs>,
    DirectoryRoot,
    RootLookup,
) {
    let (service, fs, root, lookup) = setup();
    fs.add("old", DirectoryEntryKind::Directory, true, "");
    fs.add("old/file", DirectoryEntryKind::File, true, "needle");
    fs.add("sibling", DirectoryEntryKind::Directory, true, "");
    fs.add("sibling/keep", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    (service, fs, root, lookup)
}

#[test]
fn known_folder_rename_scans_only_destination_and_preserves_unrelated_rows() {
    let (service, fs, root, lookup) = populated();
    let receipt = fs.rename(&root, "old", "new");
    fs.listed_paths.lock().unwrap().clear();
    service.renamed(root.clone(), receipt, lookup.clone());
    drain(&service);
    assert_eq!(*fs.listed_paths.lock().unwrap(), vec![relative("new")]);
    let page = query(&service, &root, lookup, "needle");
    assert_eq!(page.hits.len(), 2);
    assert!(
        page.hits
            .iter()
            .any(|hit| hit.target.relative == relative("new/file"))
    );
    assert!(
        page.hits
            .iter()
            .any(|hit| hit.target.relative == relative("sibling/keep"))
    );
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
        4
    );
}

#[test]
fn folder_rename_discovers_newly_included_and_drops_newly_excluded_descendants() {
    let (service, fs, root, lookup) = populated();
    fs.add("old/hidden", DirectoryEntryKind::File, true, "fresh needle");
    fs.hidden.lock().unwrap().insert(relative("old/hidden"));
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    let receipt = fs.rename(&root, "old", "new");
    fs.hidden.lock().unwrap().insert(relative("new/file"));
    service.renamed(root.clone(), receipt, lookup.clone());
    drain(&service);
    let page = query(&service, &root, lookup, "needle");
    assert!(
        page.hits
            .iter()
            .any(|hit| hit.target.relative == relative("new/hidden"))
    );
    assert!(
        !page
            .hits
            .iter()
            .any(|hit| hit.target.relative == relative("new/file"))
    );
    assert_eq!(page.hits.len(), 2);
}

#[test]
fn chained_rename_supersedes_running_job_without_losing_earlier_source_retirement() {
    let (service, fs, root, lookup) = populated();
    service.renamed(
        root.clone(),
        fs.rename(&root, "old", "middle"),
        lookup.clone(),
    );
    let old_job = {
        let mut queue = service.shared.queue.lock().unwrap();
        queue.order.pop_front();
        let job = queue.jobs.remove(&root.id).unwrap();
        queue.running.insert(root.id);
        queue.running_work.insert(root.id, job.work.clone());
        job
    };
    service.renamed(
        root.clone(),
        fs.rename(&root, "middle", "last"),
        lookup.clone(),
    );
    service.shared.perform(old_job);
    drain(&service);
    let page = query(&service, &root, lookup, "needle");
    assert_eq!(page.hits.len(), 2);
    assert!(
        page.hits
            .iter()
            .any(|hit| hit.target.relative == relative("last/file"))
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
        4
    );
}

#[test]
fn interrupted_initial_full_scan_cannot_become_ready_after_scoped_rename() {
    let (service, fs, root, lookup) = setup();
    fs.add("old", DirectoryEntryKind::Directory, true, "");
    fs.add("old/file", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    let old = {
        let mut q = service.shared.queue.lock().unwrap();
        q.order.pop_front();
        let job = q.jobs.remove(&root.id).unwrap();
        q.running.insert(root.id);
        q.running_work.insert(root.id, job.work.clone());
        job
    };
    service.renamed(root.clone(), fs.rename(&root, "old", "new"), lookup.clone());
    service.shared.perform(old);
    drain(&service);
    let page = query(&service, &root, lookup, "needle");
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.roots[0].phase, DirectoryIndexPhase::Failed);
    assert!(
        service
            .shared
            .reader
            .lock()
            .unwrap()
            .progress(root.workspace)
            .unwrap()[0]
            .incomplete
    );
}

#[test]
fn replaced_destination_identity_refuses_scoped_publication() {
    let (service, fs, root, lookup) = populated();
    let receipt = fs.rename(&root, "old", "new");
    fs.identities
        .lock()
        .unwrap()
        .insert(relative("new"), "replacement".into());
    service.renamed(root.clone(), receipt, lookup);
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
        4
    );
}

#[test]
fn nested_receipts_are_remapped_and_parent_scope_covers_child_once() {
    let (service, fs, root, lookup) = populated();
    fs.add("old/sub", DirectoryEntryKind::Directory, true, "");
    fs.add("old/sub/child", DirectoryEntryKind::File, true, "needle");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    service.renamed(
        root.clone(),
        fs.rename(&root, "old/sub", "old/next"),
        lookup.clone(),
    );
    service.renamed(root.clone(), fs.rename(&root, "old", "new"), lookup.clone());
    fs.listed_paths.lock().unwrap().clear();
    drain(&service);
    assert_eq!(
        *fs.listed_paths.lock().unwrap(),
        vec![relative("new"), relative("new/next")]
    );
    let page = query(&service, &root, lookup, "needle");
    assert_eq!(page.hits.len(), 3);
    assert!(
        page.hits
            .iter()
            .any(|hit| hit.target.relative == relative("new/next/child"))
    );
}

#[test]
fn directory_replacement_after_body_read_is_detected_before_atomic_publication() {
    let (service, fs, root, lookup) = populated();
    let receipt = fs.rename(&root, "old", "new");
    let weak = Arc::downgrade(&fs);
    *fs.after_read.lock().unwrap() = Some(Arc::new(move || {
        weak.upgrade()
            .unwrap()
            .identities
            .lock()
            .unwrap()
            .insert(relative("new"), "replacement".into());
    }));
    service.renamed(root.clone(), receipt, lookup);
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
        4
    );
}

#[test]
fn unavailable_child_remains_name_only_and_partial_after_folder_rename() {
    let (service, fs, root, lookup) = populated();
    fs.add("old/remote", DirectoryEntryKind::Directory, false, "");
    service
        .refresh(snapshot(&root), root.workspace, lookup.clone())
        .unwrap();
    drain(&service);
    service.renamed(root.clone(), fs.rename(&root, "old", "new"), lookup.clone());
    fs.listed_paths.lock().unwrap().clear();
    drain(&service);
    assert_eq!(*fs.listed_paths.lock().unwrap(), vec![relative("new")]);
    let page = query(&service, &root, lookup, "remote");
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].target.relative, relative("new/remote"));
    assert_eq!(page.roots[0].phase, DirectoryIndexPhase::Failed);
}

#[test]
fn pending_exact_observations_survive_rename_coalescing() {
    let (service, fs, root, lookup) = populated();
    fs.add("sibling/extra", DirectoryEntryKind::File, true, "needle");
    service.observe(
        root.clone(),
        vec![relative("sibling/extra")],
        lookup.clone(),
    );
    service.renamed(root.clone(), fs.rename(&root, "old", "new"), lookup.clone());
    drain(&service);
    assert_eq!(query(&service, &root, lookup, "needle").hits.len(), 3);
}

#[test]
fn file_rename_uses_exact_observations_without_subtree_recursion() {
    let (service, fs, root, lookup) = populated();
    service.renamed(
        root.clone(),
        fs.rename(&root, "old/file", "old/renamed"),
        lookup.clone(),
    );
    fs.listed_paths.lock().unwrap().clear();
    drain(&service);
    assert!(
        fs.listed_paths
            .lock()
            .unwrap()
            .iter()
            .all(|path| path == &relative("old"))
    );
    let page = query(&service, &root, lookup, "needle");
    assert_eq!(page.hits.len(), 2);
    assert!(
        page.hits
            .iter()
            .any(|hit| hit.target.relative == relative("old/renamed"))
    );
}

#[test]
fn rename_queue_is_bounded_and_overflow_requires_refresh() {
    let (service, fs, root, lookup) = populated();
    for index in 0..129 {
        let (source, destination) = if index % 2 == 0 {
            ("old", "new")
        } else {
            ("new", "old")
        };
        service.renamed(
            root.clone(),
            fs.rename(&root, source, destination),
            lookup.clone(),
        );
    }
    {
        let queue = service.shared.queue.lock().unwrap();
        let Work::Renames(changes) = &queue.jobs[&root.id].work else {
            panic!()
        };
        assert_eq!(changes.events.len(), 128);
        assert!(queue.needs_refresh.contains(&root.id));
    }
    drain(&service);
    assert_eq!(
        service.statuses(root.workspace).unwrap()[0].phase,
        DirectoryIndexPhase::Failed
    );
}
