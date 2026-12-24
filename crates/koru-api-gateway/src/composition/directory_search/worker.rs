// SPDX-License-Identifier: MPL-2.0

use super::*;

pub(super) fn cancelled() -> DirectoryError {
    DirectoryError::new(
        "directory_scan_cancelled",
        "The folder binding changed during indexing",
    )
}
fn root_unavailable(failure: &DirectoryError) -> bool {
    matches!(
        failure.code,
        "directory_root_unavailable" | "store_unavailable" | "directory_worker_failed"
    )
}

fn same_components(a: &DirectoryPath, b: &DirectoryPath) -> bool {
    index::path_within(a, b).unwrap_or(false) && index::path_within(b, a).unwrap_or(false)
}

fn separator_spellings(path: &DirectoryPath) -> Vec<DirectoryPath> {
    let mut canonical = path.clone();
    if let DirectoryPath::WindowsWide(units) = &mut canonical {
        for unit in units {
            if *unit == 47 {
                *unit = 92;
            }
        }
    }
    if canonical == *path {
        vec![canonical]
    } else {
        vec![path.clone(), canonical]
    }
}

impl Shared {
    pub(super) fn run(self: Arc<Self>) {
        loop {
            let job = {
                let Ok(mut queue) = self.queue.lock() else {
                    return;
                };
                while queue.order.is_empty() && !queue.stopped {
                    queue = match self.wake.wait(queue) {
                        Ok(queue) => queue,
                        Err(_) => return,
                    };
                }
                if queue.stopped {
                    return;
                }
                let id = queue.order.pop_front().unwrap();
                let Some(job) = queue.jobs.remove(&id) else {
                    continue;
                };
                queue.running.insert(id);
                queue.running_work.insert(id, job.work.clone());
                job
            };
            self.perform(job);
        }
    }
    fn current(&self, job: &Job) -> DirectoryResult<()> {
        let queue = lock(&self.queue)?;
        if queue.stopped
            || queue
                .versions
                .get(&job.root.id)
                .copied()
                .unwrap_or_default()
                != job.version
            || !queue.bindings.get(&job.root.id).is_some_and(|r| {
                r.status == DirectoryRootStatus::Active && same_binding(&r.root, &job.root)
            })
        {
            return Err(cancelled());
        }
        Ok(())
    }
    pub(super) fn fresh(&self, job: &Job) -> DirectoryResult<()> {
        self.current(job)?;
        let current = (job.lookup)(job.root.id)?;
        if !same_binding(&current, &job.root) {
            return Err(cancelled());
        }
        self.current(job)
    }
    /// Acquire the writer while the binding check is protected, then release
    /// the queue before normalization/SQL. Reconciliation is serialized after
    /// this writer, while independent readers and queue requests remain free.
    pub(super) fn publish<T>(
        &self,
        job: &Job,
        apply: impl FnOnce(&index::DirectoryIndex) -> index::Result<T>,
    ) -> DirectoryResult<T> {
        let queue = lock(&self.queue)?;
        if queue.stopped
            || queue
                .versions
                .get(&job.root.id)
                .copied()
                .unwrap_or_default()
                != job.version
            || !queue.bindings.get(&job.root.id).is_some_and(|r| {
                r.status == DirectoryRootStatus::Active && same_binding(&r.root, &job.root)
            })
        {
            return Err(cancelled());
        }
        let writer = lock(&self.db)?;
        drop(queue);
        apply(&writer).map_err(error)
    }
    pub(super) fn perform(&self, job: Job) {
        let result = match &job.work {
            Work::Full => self.full_scan(&job),
            Work::Paths(paths) => self.observations(&job, paths),
            Work::Renames(changes) => self.rename_subtrees(&job, changes),
        };
        let Ok(mut queue) = self.queue.lock() else {
            return;
        };
        queue.running.remove(&job.root.id);
        queue.running_work.remove(&job.root.id);
        if queue
            .versions
            .get(&job.root.id)
            .copied()
            .unwrap_or_default()
            != job.version
        {
            return;
        }
        if queue.jobs.contains_key(&job.root.id) {
            return;
        }
        let outcome = match result {
            Ok(false) => (DirectoryIndexPhase::Ready, None),
            Ok(true) => (DirectoryIndexPhase::Failed, Some("Some folders could not be scanned; available files were indexed. Refresh to retry.".into())),
            Err(failure) if failure.code == "directory_scan_cancelled" => (
                DirectoryIndexPhase::Failed,
                Some("The index changed during scanning; refresh to retry.".into()),
            ),
            Err(failure) => {
                let phase = if root_unavailable(&failure) || failure.code == "directory_unavailable" { DirectoryIndexPhase::Unavailable } else { DirectoryIndexPhase::Failed };
                (phase, Some(failure.message))
            }
        };
        let outcome = if queue.needs_refresh.contains(&job.root.id) {
            (
                DirectoryIndexPhase::Failed,
                Some("Some file updates could not be queued; refresh local files.".into()),
            )
        } else {
            outcome
        };
        queue.outcomes.insert(job.root.id, outcome);
    }
    fn entry(&self, job: &Job, entry: &DirectoryEntry) -> DirectoryResult<index::Entry> {
        self.fresh(job)?;
        let mut body = None;
        let mut stamp = String::new();
        if entry.kind == DirectoryEntryKind::File && entry.locally_available {
            match self.fs.read_index_text(&job.root, &entry.relative) {
                Ok(Some(file)) => {
                    stamp = file.revision;
                    body = Some(
                        String::from_utf8(file.bytes)
                            .map_err(|_| error("Native index reader returned invalid UTF-8"))?,
                    );
                }
                Ok(None) => (),
                // A placeholder that changed availability contributes its name;
                // an I/O failure is not evidence that its earlier content vanished.
                Err(failure) if failure.code == "directory_unavailable" => (),
                Err(failure) => return Err(failure),
            }
        }
        self.fresh(job)?;
        self.fs.external_path(&job.root, &entry.relative)?;
        Ok(index::Entry {
            path: entry.relative.clone(),
            name: entry.name.clone(),
            relative_label: label(&entry.relative),
            kind: match entry.kind {
                DirectoryEntryKind::File => index::EntryKind::File,
                DirectoryEntryKind::Directory => index::EntryKind::Folder,
                DirectoryEntryKind::Link => index::EntryKind::Link,
            },
            body,
            stamp,
        })
    }
    fn full_scan(&self, job: &Job) -> DirectoryResult<bool> {
        self.fresh(job)?;
        // Verify the physical root before beginning. Missing/unavailable roots
        // hide retained rows; a failed child traversal never proves deletion.
        let initial = match self
            .fs
            .entries(&job.root, &DirectoryPath::from_path(Path::new("")))
        {
            Ok(listing) => listing,
            Err(failure) => {
                self.publish(job, |db| db.set_unavailable(job.root.id))?;
                return Err(failure);
            }
        };
        let token = self.publish(job, |db| db.begin_scan(&spec(&job.root)))?;
        let result = self.scan_generation(job, &token, initial);
        if result.is_err() {
            let _ = lock(&self.db).and_then(|db| db.cancel_scan(&token).map_err(error));
        }
        if result.is_err()
            && (result.as_ref().is_err_and(root_unavailable)
                || self
                    .fs
                    .external_path(&job.root, &DirectoryPath::from_path(Path::new("")))
                    .is_err())
        {
            let _ = self.publish(job, |db| db.set_unavailable(job.root.id));
        }
        result
    }
    fn scan_generation(
        &self,
        job: &Job,
        token: &index::ScanToken,
        initial: DirectoryListing,
    ) -> DirectoryResult<bool> {
        let incomplete = self.collect_tree(job, token, initial)?;
        self.validate_staged(job, token)?;
        self.fresh(job)?;
        self.fs
            .external_path(&job.root, &DirectoryPath::from_path(Path::new("")))?;
        let published = self.publish(job, |db| {
            if incomplete {
                db.complete_partial_scan(token)
            } else {
                db.complete_scan(token)
            }
        })?;
        if !published {
            return Err(cancelled());
        }
        Ok(incomplete)
    }
    pub(super) fn collect_tree(
        &self,
        job: &Job,
        token: &index::ScanToken,
        initial: DirectoryListing,
    ) -> DirectoryResult<bool> {
        let mut directories = VecDeque::new();
        let mut listing = Some(initial);
        let mut batch = Vec::new();
        let mut bytes = 0;
        let mut incomplete = false;
        loop {
            self.fresh(job)?;
            if !lock(&self.db)?.token_is_current(token).map_err(error)? {
                return Err(cancelled());
            }
            let current = if let Some(initial) = listing.take() {
                initial
            } else {
                let Some(relative) = directories.pop_front() else {
                    break;
                };
                match self.fs.entries(&job.root, &relative) {
                    Ok(listing) => listing,
                    Err(failure) if !root_unavailable(&failure) => {
                        incomplete = true;
                        continue;
                    }
                    Err(failure) => return Err(failure),
                }
            };
            for entry in current.entries {
                if entry.kind == DirectoryEntryKind::Directory {
                    if entry.locally_available {
                        directories.push_back(entry.relative.clone());
                    } else {
                        incomplete = true;
                    }
                }
                let observed = match self.entry(job, &entry) {
                    Ok(entry) => entry,
                    Err(failure)
                        if !root_unavailable(&failure)
                            && failure.code != "directory_scan_cancelled" =>
                    {
                        incomplete = true;
                        continue;
                    }
                    Err(failure) => return Err(failure),
                };
                let size = observed.body.as_ref().map_or(0, String::len);
                if !batch.is_empty() && (batch.len() >= BATCH_ENTRIES || bytes + size > BATCH_BYTES)
                {
                    self.stage(job, token, &batch)?;
                    batch.clear();
                    bytes = 0;
                }
                bytes += size;
                batch.push(observed);
            }
        }
        if !batch.is_empty() {
            self.stage(job, token, &batch)?;
        }
        Ok(incomplete)
    }
    pub(super) fn validate_staged(
        &self,
        job: &Job,
        token: &index::ScanToken,
    ) -> DirectoryResult<()> {
        // Recheck all staged inclusion metadata immediately before the atomic
        // publication, without retaining a second copy of any body text.
        let mut offset = 0;
        loop {
            self.fresh(job)?;
            let paths = lock(&self.db)?
                .staged_observations(token, offset, BATCH_ENTRIES)
                .map_err(error)?
                .ok_or_else(cancelled)?;
            if paths.is_empty() {
                break;
            }
            for (path, stamp) in &paths {
                self.fs.external_path(&job.root, path)?;
                self.check_revision(job, path, stamp)?;
            }
            offset += paths.len();
        }
        Ok(())
    }
    fn stage(
        &self,
        job: &Job,
        token: &index::ScanToken,
        entries: &[index::Entry],
    ) -> DirectoryResult<()> {
        self.fresh(job)?;
        for entry in entries {
            self.fs.external_path(&job.root, &entry.path)?;
            self.check_revision(job, &entry.path, &entry.stamp)?;
        }
        if !self.publish(job, |db| db.stage(token, entries))? {
            return Err(cancelled());
        }
        Ok(())
    }
    fn check_revision(&self, job: &Job, path: &DirectoryPath, stamp: &str) -> DirectoryResult<()> {
        if !stamp.is_empty() && self.fs.index_revision(&job.root, path)? != stamp {
            return Err(DirectoryError::new(
                "changed_on_disk",
                "The file changed during indexing; refresh to retry",
            ));
        }
        Ok(())
    }
    fn observed_entry(
        &self,
        root: &DirectoryRoot,
        path: &DirectoryPath,
        listing: DirectoryListing,
    ) -> DirectoryResult<DirectoryEntry> {
        if let Some(entry) = listing
            .entries
            .iter()
            .find(|entry| same_components(&entry.relative, path))
        {
            return Ok(entry.clone());
        }
        // The native port resolves real spelling through held metadata handles.
        // Use that returned address, not casefolding (Windows directories may
        // be case-sensitive), and reuse this one listing without recursion.
        let absolute = self.fs.external_path(root, path)?.to_path_buf().ok();
        let base = root.path.to_path_buf().ok();
        let canonical = absolute
            .as_ref()
            .filter(|path| path.is_absolute())
            .zip(base.as_ref().filter(|path| path.is_absolute()))
            .and_then(|(absolute, base)| absolute.strip_prefix(base).ok())
            .map(DirectoryPath::from_path);
        if let Some(canonical) = canonical {
            if let Some(entry) = listing
                .entries
                .into_iter()
                .find(|entry| same_components(&entry.relative, &canonical))
            {
                return Ok(entry);
            }
        }
        Err(DirectoryError::new(
            "directory_spelling_unresolved",
            "The file spelling could not be matched safely; refresh local files",
        ))
    }
    pub(super) fn observations(
        &self,
        job: &Job,
        paths: &HashSet<DirectoryPath>,
    ) -> DirectoryResult<bool> {
        let mut incomplete = false;
        for path in paths {
            self.fresh(job)?;
            let native = path.to_path_buf().map_err(error)?;
            let observed = if native.as_os_str().is_empty() {
                self.fs.entries(&job.root, path)
            } else {
                let parent = DirectoryPath::from_path(native.parent().unwrap_or(Path::new("")));
                match self.fs.entries(&job.root, &parent) {
                    Ok(listing) => match self.observed_entry(&job.root, path, listing) {
                        Ok(entry)
                            if entry.kind == DirectoryEntryKind::Directory
                                && entry.locally_available =>
                        {
                            self.fs
                                .entries(&job.root, &entry.relative)
                                .map(|mut listing| {
                                    listing.entries.push(entry);
                                    listing
                                })
                        }
                        Ok(entry) => Ok(DirectoryListing {
                            entries: vec![entry],
                        }),
                        Err(failure) => Err(failure),
                    },
                    Err(failure) => Err(failure),
                }
            };
            let listing = match observed {
                Ok(listing) => listing,
                Err(failure) if absent(&failure) => {
                    self.fresh(job)?;
                    self.publish(job, |db| {
                        db.remove_entries(job.root.id, &separator_spellings(path))
                    })?;
                    continue;
                }
                Err(failure) if !root_unavailable(&failure) => {
                    incomplete = true;
                    continue;
                }
                Err(failure) => return Err(failure),
            };
            // Each entry is published separately so a 5 MiB body never turns
            // a large visible folder into an unbounded content allocation.
            for entry in listing.entries {
                match self.entry(job, &entry) {
                    Ok(entry) => {
                        self.fresh(job)?;
                        self.check_revision(job, &entry.path, &entry.stamp)?;
                        self.publish(job, |db| db.upsert_entries(&spec(&job.root), &[entry]))?;
                    }
                    Err(failure) if absent(&failure) => {
                        self.fresh(job)?;
                        self.publish(job, |db| db.remove_entries(job.root.id, &[entry.relative]))?;
                    }
                    Err(failure)
                        if !root_unavailable(&failure)
                            && failure.code != "directory_scan_cancelled" =>
                    {
                        incomplete = true
                    }
                    Err(failure) => return Err(failure),
                }
            }
        }
        Ok(incomplete)
    }
}
