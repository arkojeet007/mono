// SPDX-License-Identifier: MPL-2.0

//! Device-local disposable index. Filesystem/Store calls never run under an
//! index or queue lock. One serial worker coalesces bounded root/path work.

use koru_api_gateway_core::directory_roots::search::{DirectorySearch, RootLookup};
use koru_api_gateway_core::directory_roots::{DirectoryError, DirectoryFs, DirectoryResult};
use koru_api_wire::directory_roots::*;
use koru_search::directory_files as index;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::Path,
    sync::{Arc, Condvar, Mutex, MutexGuard},
};

#[path = "directory_search/renames.rs"]
mod renames;
#[cfg(test)]
#[path = "directory_search/tests.rs"]
mod tests;
#[path = "directory_search/worker.rs"]
mod worker;

const MAX_QUEUED_ROOTS: usize = 128;
const MAX_OBSERVED_PATHS: usize = 1024;
const BATCH_ENTRIES: usize = 64;
const BATCH_BYTES: usize = 8 * 1024 * 1024;

fn error(error: impl std::fmt::Display) -> DirectoryError {
    DirectoryError::new("directory_index_failed", error.to_string())
}
fn lock<T>(mutex: &Mutex<T>) -> DirectoryResult<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| error("The local index worker stopped unexpectedly"))
}
fn same_binding(a: &DirectoryRoot, b: &DirectoryRoot) -> bool {
    a.id == b.id && a.workspace == b.workspace && a.path == b.path && a.identity == b.identity
}
fn label(path: &DirectoryPath) -> String {
    path.to_path_buf()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}
fn spec(root: &DirectoryRoot) -> index::RootSpec {
    index::RootSpec {
        root: root.id,
        workspace: root.workspace,
        identity: format!("{}|{:?}", root.identity.object_key, root.path),
        label: label(&root.path),
    }
}
fn absent(error: &DirectoryError) -> bool {
    error.code == "not_found"
}

#[derive(Clone)]
enum Work {
    Full,
    Paths(HashSet<DirectoryPath>),
    Renames(renames::Changes),
}
#[derive(Clone)]
struct Job {
    root: DirectoryRoot,
    version: u64,
    work: Work,
    lookup: RootLookup,
}
#[derive(Default)]
struct Queue {
    stopped: bool,
    last_registry_revision: u64,
    bindings: HashMap<DirectoryRootId, DirectoryRootState>,
    versions: HashMap<DirectoryRootId, u64>,
    jobs: HashMap<DirectoryRootId, Job>,
    order: VecDeque<DirectoryRootId>,
    running: HashSet<DirectoryRootId>,
    running_work: HashMap<DirectoryRootId, Work>,
    next_rename: u64,
    outcomes: HashMap<DirectoryRootId, (DirectoryIndexPhase, Option<String>)>,
    needs_refresh: HashSet<DirectoryRootId>,
}
struct Shared {
    db: Mutex<index::DirectoryIndex>,
    reader: Mutex<index::DirectoryIndex>,
    database_path: Option<std::path::PathBuf>,
    queue: Mutex<Queue>,
    wake: Condvar,
    fs: Arc<dyn DirectoryFs>,
}
pub(crate) struct DirectorySearchService {
    shared: Arc<Shared>,
}

impl DirectorySearchService {
    pub fn open(path: &Path, fs: Arc<dyn DirectoryFs>) -> DirectoryResult<Self> {
        let (writer, reader) = index::DirectoryIndex::pair(path).map_err(error)?;
        let shared = Arc::new(Shared {
            db: Mutex::new(writer),
            reader: Mutex::new(reader),
            database_path: Some(path.to_owned()),
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            fs,
        });
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("koru-directory-index".into())
            .spawn(move || worker.run())
            .map_err(error)?;
        Ok(Self { shared })
    }
    fn enqueue(
        &self,
        root: DirectoryRoot,
        mut work: Work,
        lookup: RootLookup,
    ) -> DirectoryResult<()> {
        let mut queue = lock(&self.shared.queue)?;
        if queue.stopped {
            return Err(error("The local index worker has stopped"));
        }
        let Some(binding) = queue.bindings.get(&root.id) else {
            return Ok(());
        };
        if binding.status != DirectoryRootStatus::Active || !same_binding(&binding.root, &root) {
            return Ok(());
        }
        if matches!(work, Work::Full) {
            queue.needs_refresh.remove(&root.id);
        }
        // Explicit Refresh supersedes a running generation. Pending path
        // observations are included by the replacement full scan.
        if matches!(work, Work::Full) && queue.running.contains(&root.id) {
            *queue.versions.entry(root.id).or_default() += 1;
        }
        if let Work::Renames(changes) = &mut work {
            if queue.running.contains(&root.id) {
                *queue.versions.entry(root.id).or_default() += 1;
                match queue.running_work.get(&root.id).cloned() {
                    Some(Work::Full) | None => changes.interrupted = true,
                    Some(running) => {
                        if renames::merge(&mut work, running) {
                            queue.needs_refresh.insert(root.id);
                        }
                    }
                }
            }
        }
        let version = *queue.versions.entry(root.id).or_default();
        if let Some(job) = queue.jobs.get_mut(&root.id) {
            job.version = version;
            if renames::merge(&mut job.work, work) {
                queue.needs_refresh.insert(root.id);
                queue.outcomes.insert(
                    root.id,
                    (
                        DirectoryIndexPhase::Failed,
                        Some("Some file updates could not be queued; refresh local files.".into()),
                    ),
                );
            }
            return Ok(());
        }
        if queue.jobs.len() >= MAX_QUEUED_ROOTS {
            return Err(error("The local index queue is full; refresh to retry"));
        }
        queue
            .outcomes
            .insert(root.id, (DirectoryIndexPhase::Indexing, None));
        queue.order.push_back(root.id);
        queue.jobs.insert(
            root.id,
            Job {
                root,
                version,
                work,
                lookup,
            },
        );
        self.shared.wake.notify_one();
        Ok(())
    }
    fn statuses(&self, workspace: WorkspaceId) -> DirectoryResult<Vec<DirectoryIndexStatus>> {
        // Observe queued/running work first. Completion between this snapshot
        // and the database read must not upgrade an older response to Ready.
        let (bindings, outcomes) = {
            let queue = lock(&self.shared.queue)?;
            (queue.bindings.clone(), queue.outcomes.clone())
        };
        let mut progress = lock(&self.shared.reader)?
            .progress(workspace)
            .map_err(error)?;
        for binding in bindings
            .values()
            .filter(|binding| binding.root.workspace == workspace)
        {
            if !progress
                .iter()
                .any(|progress| progress.root == binding.root.id)
            {
                progress.push(index::RootProgress {
                    root: binding.root.id,
                    label: label(&binding.root.path),
                    available: binding.status == DirectoryRootStatus::Active,
                    scanning: false,
                    incomplete: false,
                    published_entries: 0,
                    staged_entries: 0,
                });
            }
        }
        Ok(progress
            .into_iter()
            .map(|root| {
                let fallback = if !root.available {
                    DirectoryIndexPhase::Unavailable
                } else if root.scanning {
                    DirectoryIndexPhase::Indexing
                } else if root.incomplete {
                    DirectoryIndexPhase::Failed
                } else if root.published_entries == 0 {
                    DirectoryIndexPhase::NotIndexed
                } else {
                    DirectoryIndexPhase::Ready
                };
                let (mut phase, detail) = outcomes
                    .get(&root.root)
                    .cloned()
                    .unwrap_or((fallback, None));
                if root.scanning || phase == DirectoryIndexPhase::Indexing {
                    phase = DirectoryIndexPhase::Indexing;
                } else if root.incomplete && phase == DirectoryIndexPhase::Ready {
                    phase = DirectoryIndexPhase::Failed;
                }
                DirectoryIndexStatus {
                    root: root.root,
                    phase,
                    indexed_entries: root.published_entries,
                    error: detail,
                }
            })
            .collect())
    }
    fn data_with_status<T>(
        &self,
        workspace: WorkspaceId,
        read: impl FnOnce() -> DirectoryResult<T>,
    ) -> DirectoryResult<(Vec<DirectoryIndexStatus>, T)> {
        let status = self.statuses(workspace)?;
        Ok((status, read()?))
    }
    fn hide_unavailable(&self, root: &DirectoryRoot) -> DirectoryResult<()> {
        let mut queue = lock(&self.shared.queue)?;
        if queue
            .bindings
            .get(&root.id)
            .is_some_and(|binding| same_binding(&binding.root, root))
        {
            lock(&self.shared.db)?
                .set_unavailable(root.id)
                .map_err(error)?;
            queue
                .outcomes
                .insert(root.id, (DirectoryIndexPhase::Unavailable, None));
        }
        Ok(())
    }
    fn ensure_started(
        &self,
        snapshot: &DirectoryRootsSnapshot,
        workspace: WorkspaceId,
        lookup: RootLookup,
    ) -> DirectoryResult<()> {
        let queue = lock(&self.shared.queue)?;
        let roots: Vec<_> = snapshot
            .roots
            .iter()
            .filter(|r| {
                r.root.workspace == workspace
                    && r.status == DirectoryRootStatus::Active
                    && !queue.outcomes.contains_key(&r.root.id)
            })
            .map(|r| r.root.clone())
            .collect();
        drop(queue);
        for root in roots {
            self.enqueue(root, Work::Full, lookup.clone())?;
        }
        Ok(())
    }
}
impl Drop for DirectorySearchService {
    fn drop(&mut self) {
        if let Ok(mut queue) = self.shared.queue.lock() {
            queue.stopped = true;
            queue.jobs.clear();
            queue.order.clear();
            self.shared.wake.notify_all();
        }
    }
}

fn degrade(
    statuses: &mut [DirectoryIndexStatus],
    root: DirectoryRootId,
    phase: DirectoryIndexPhase,
) {
    if let Some(status) = statuses.iter_mut().find(|status| status.root == root) {
        status.phase = phase;
        status.error =
            Some("Local files changed or became unavailable; refresh local files.".into());
    }
}

impl DirectorySearch for DirectorySearchService {
    fn reconcile(&self, snapshot: DirectoryRootsSnapshot) -> DirectoryResult<()> {
        let mut queue = lock(&self.shared.queue)?;
        // Registry mutation revisions order add/remove/rebind. Equal revisions
        // still carry lifecycle changes, verified independently by RootLookup.
        if snapshot.revision < queue.last_registry_revision {
            return Ok(());
        }
        queue.last_registry_revision = snapshot.revision;
        let roots: HashMap<_, _> = snapshot
            .roots
            .iter()
            .map(|r| (r.root.id, r.clone()))
            .collect();
        // Queries of an unchanged catalog must not wait for a writer batch.
        // RootLookup still checks lifecycle/identity before returning any hit.
        if queue.bindings == roots {
            return Ok(());
        }
        let changed: Vec<_> = queue
            .bindings
            .iter()
            .filter(|(id, before)| {
                roots.get(id).is_none_or(|after| {
                    before.status != after.status || !same_binding(&before.root, &after.root)
                })
            })
            .map(|(id, _)| *id)
            .collect();
        for id in changed {
            *queue.versions.entry(id).or_default() += 1;
            queue.jobs.remove(&id);
            queue.order.retain(|queued| *queued != id);
            queue.outcomes.remove(&id);
            queue.needs_refresh.remove(&id);
            queue.running_work.remove(&id);
        }
        let db = lock(&self.shared.db)?;
        db.reconcile_roots(
            &snapshot
                .roots
                .iter()
                .map(|r| spec(&r.root))
                .collect::<Vec<_>>(),
        )
        .map_err(error)?;
        for root in &snapshot.roots {
            if root.status != DirectoryRootStatus::Active {
                db.set_unavailable(root.root.id).map_err(error)?;
                queue
                    .outcomes
                    .insert(root.root.id, (DirectoryIndexPhase::Unavailable, None));
            }
        }
        queue.bindings = roots;
        Ok(())
    }
    fn refresh(
        &self,
        snapshot: DirectoryRootsSnapshot,
        workspace: WorkspaceId,
        lookup: RootLookup,
    ) -> DirectoryResult<Vec<DirectoryIndexStatus>> {
        self.reconcile(snapshot.clone())?;
        for binding in snapshot
            .roots
            .into_iter()
            .filter(|r| r.root.workspace == workspace && r.status == DirectoryRootStatus::Active)
        {
            self.enqueue(binding.root, Work::Full, lookup.clone())?;
        }
        self.statuses(workspace)
    }
    fn observe(&self, root: DirectoryRoot, paths: Vec<DirectoryPath>, lookup: RootLookup) {
        // No native I/O here. Initial discovery remains a full bounded scan;
        // later visible-folder observations touch immediate children only.
        let initial = lock(&self.shared.queue).is_ok_and(|mut queue| {
            // The gateway obtained this root through its immediately preceding
            // active-root lookup. Execution still revalidates it independently.
            queue
                .bindings
                .entry(root.id)
                .or_insert_with(|| DirectoryRootState {
                    root: root.clone(),
                    status: DirectoryRootStatus::Active,
                });
            !queue.outcomes.contains_key(&root.id)
        });
        let overflow = !initial && paths.len() > MAX_OBSERVED_PATHS;
        let work = if initial {
            Work::Full
        } else {
            Work::Paths(paths.into_iter().take(MAX_OBSERVED_PATHS).collect())
        };
        let id = root.id;
        let failed = self.enqueue(root, work, lookup).is_err();
        if failed || overflow {
            if let Ok(mut queue) = self.shared.queue.lock() {
                queue.needs_refresh.insert(id);
                queue.outcomes.insert(
                    id,
                    (
                        DirectoryIndexPhase::Failed,
                        Some("Some file updates could not be queued; refresh local files.".into()),
                    ),
                );
            }
        }
    }
    fn renamed(&self, root: DirectoryRoot, receipt: DirectoryRenameResult, lookup: RootLookup) {
        if receipt.source.root != root.id {
            return;
        }
        if receipt.entry.entry.kind != DirectoryEntryKind::Directory {
            self.observe(
                root,
                vec![receipt.source.relative, receipt.entry.entry.relative],
                lookup,
            );
            return;
        }
        let order = match lock(&self.shared.queue) {
            Ok(mut queue) => {
                queue
                    .bindings
                    .entry(root.id)
                    .or_insert_with(|| DirectoryRootState {
                        root: root.clone(),
                        status: DirectoryRootStatus::Active,
                    });
                queue.next_rename = queue
                    .next_rename
                    .checked_add(1)
                    .expect("rename queue order exhausted");
                queue.next_rename
            }
            Err(_) => return,
        };
        let id = root.id;
        let work = Work::Renames(renames::Changes {
            events: vec![(order, receipt)],
            ..Default::default()
        });
        if self.enqueue(root, work, lookup).is_err() {
            if let Ok(mut queue) = self.shared.queue.lock() {
                queue.needs_refresh.insert(id);
                queue.outcomes.insert(
                    id,
                    (
                        DirectoryIndexPhase::Failed,
                        Some(
                            "The renamed folder could not be indexed; refresh local files.".into(),
                        ),
                    ),
                );
            }
        }
    }
    fn query(
        &self,
        snapshot: DirectoryRootsSnapshot,
        request: DirectorySearchQuery,
        lookup: RootLookup,
    ) -> DirectoryResult<DirectorySearchPage> {
        self.reconcile(snapshot.clone())?;
        self.ensure_started(&snapshot, request.workspace, lookup.clone())?;
        let limit = if request.limit == 0 {
            50
        } else {
            request.limit.min(100)
        } as usize;
        let (mut roots, candidates) = self.data_with_status(request.workspace, || {
            lock(&self.shared.reader)?
                .query_page(
                    request.workspace,
                    &request.query,
                    request.offset as usize,
                    limit,
                )
                .map_err(error)
        })?;
        let candidate_count = candidates.hits.len() as u32;
        // Even an empty candidate page must not claim Ready for a root that
        // disappeared since the catalog snapshot was obtained.
        for status in &mut roots {
            let valid = snapshot
                .roots
                .iter()
                .find(|binding| binding.root.id == status.root)
                .filter(|binding| binding.status == DirectoryRootStatus::Active)
                .is_some_and(|binding| {
                    lookup(status.root).is_ok_and(|current| {
                        same_binding(&current, &binding.root)
                            && self
                                .shared
                                .fs
                                .external_path(&current, &DirectoryPath::from_path(Path::new("")))
                                .is_ok()
                    })
                });
            if !valid {
                status.phase = DirectoryIndexPhase::Unavailable;
                status.error = Some("The folder is unavailable.".into());
            }
        }
        let mut hits = Vec::new();
        let mut evictions: HashMap<_, Vec<_>> = HashMap::new();
        for hit in candidates.hits {
            let Some(expected) = snapshot
                .roots
                .iter()
                .find(|r| r.root.id == hit.root && r.status == DirectoryRootStatus::Active)
            else {
                continue;
            };
            let current = match lookup(hit.root) {
                Ok(root)
                    if same_binding(&root, &expected.root)
                        && root.workspace == request.workspace =>
                {
                    root
                }
                _ => {
                    degrade(&mut roots, hit.root, DirectoryIndexPhase::Unavailable);
                    continue;
                }
            };
            let root_path = DirectoryPath::from_path(Path::new(""));
            if self.shared.fs.external_path(&current, &root_path).is_err() {
                self.hide_unavailable(&current)?;
                degrade(&mut roots, hit.root, DirectoryIndexPhase::Unavailable);
                continue;
            }
            match self.shared.fs.external_path(&current, &hit.path) {
                Ok(_) => (),
                Err(failure) => {
                    // A disappearing root is never evidence of an individual
                    // file deletion, even if it vanished after the first check.
                    if absent(&failure)
                        && self.shared.fs.external_path(&current, &root_path).is_ok()
                    {
                        evictions.entry(hit.root).or_default().push(hit.path);
                    }
                    continue;
                }
            }
            // A metadata-only revision check prevents publishing an old body
            // after replacement without reading contents or listing siblings.
            if hit.field == index::MatchedField::Body {
                if !self
                    .shared
                    .fs
                    .index_revision(&current, &hit.path)
                    .is_ok_and(|revision| revision == hit.stamp)
                {
                    degrade(&mut roots, hit.root, DirectoryIndexPhase::Failed);
                    continue;
                }
            }
            if !lookup(hit.root).is_ok_and(|now| same_binding(&now, &current)) {
                degrade(&mut roots, hit.root, DirectoryIndexPhase::Unavailable);
                continue;
            }
            hits.push(DirectorySearchHit {
                target: DirectoryTarget {
                    root: hit.root,
                    relative: hit.path,
                },
                name: hit.name,
                kind: match hit.kind {
                    index::EntryKind::File => DirectoryEntryKind::File,
                    index::EntryKind::Folder => DirectoryEntryKind::Directory,
                    index::EntryKind::Link => DirectoryEntryKind::Link,
                },
                root_label: hit.root_label,
                path_label: hit.relative_label,
                matched_field: if hit.field == index::MatchedField::Body {
                    DirectoryMatchedField::Contents
                } else {
                    DirectoryMatchedField::Name
                },
                snippet: hit.snippet,
            });
        }
        let mut removed = 0u32;
        for (root, paths) in &evictions {
            let Some(expected) = snapshot
                .roots
                .iter()
                .find(|binding| binding.root.id == *root)
            else {
                continue;
            };
            if !lookup(*root).is_ok_and(|current| same_binding(&current, &expected.root)) {
                continue;
            }
            let queue = lock(&self.shared.queue)?;
            if queue.bindings.get(root).is_some_and(|binding| {
                binding.status == DirectoryRootStatus::Active
                    && same_binding(&binding.root, &expected.root)
            }) {
                lock(&self.shared.db)?
                    .remove_entries(*root, paths)
                    .map_err(error)?;
                removed += paths.len() as u32;
            }
        }
        Ok(DirectorySearchPage {
            hits,
            roots,
            next_offset: candidates.has_more.then_some(
                request
                    .offset
                    .saturating_add(candidate_count)
                    .saturating_sub(removed),
            ),
        })
    }
    fn stats(
        &self,
        snapshot: DirectoryRootsSnapshot,
        workspace: WorkspaceId,
    ) -> DirectoryResult<DirectoryIndexStats> {
        self.reconcile(snapshot)?;
        let (roots, statistics) = self.data_with_status(workspace, || {
            lock(&self.shared.reader)?.stats().map_err(error)
        })?;
        let mut disk_bytes = 0u64;
        if let Some(path) = &self.shared.database_path {
            for suffix in ["", "-wal", "-shm"] {
                let mut file = path.as_os_str().to_os_string();
                file.push(suffix);
                match std::fs::metadata(std::path::PathBuf::from(file)) {
                    Ok(metadata) => disk_bytes = disk_bytes.saturating_add(metadata.len()),
                    Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => (),
                    Err(failure) => return Err(error(failure)),
                }
            }
        }
        Ok(DirectoryIndexStats {
            rows: statistics.published_entries,
            disk_bytes,
            roots,
        })
    }
}
