// SPDX-License-Identifier: MPL-2.0

use super::*;

const MAX_RENAMES: usize = 128;

#[derive(Clone, Default)]
pub(super) struct Changes {
    pub events: Vec<(u64, DirectoryRenameResult)>,
    pub paths: HashSet<DirectoryPath>,
    pub interrupted: bool,
}

fn paths(current: &mut HashSet<DirectoryPath>, incoming: HashSet<DirectoryPath>) -> bool {
    let mut overflow = false;
    for path in incoming {
        if current.len() < MAX_OBSERVED_PATHS || current.contains(&path) {
            current.insert(path);
        } else {
            overflow = true;
        }
    }
    overflow
}

/// Merge receipts by host enqueue order, including an interrupted running job.
/// Each receipt is small; no file bytes or cached body text live in the queue.
pub(super) fn merge(current: &mut Work, incoming: Work) -> bool {
    match (current, incoming) {
        (Work::Full, _) => false,
        (current, Work::Full) => {
            *current = Work::Full;
            false
        }
        (Work::Paths(current), Work::Paths(incoming)) => paths(current, incoming),
        (Work::Renames(current), Work::Paths(incoming)) => paths(&mut current.paths, incoming),
        (current @ Work::Paths(_), Work::Renames(mut incoming)) => {
            let Work::Paths(prior) = std::mem::replace(current, Work::Paths(HashSet::new())) else {
                unreachable!()
            };
            let overflow = paths(&mut incoming.paths, prior);
            *current = Work::Renames(incoming);
            overflow
        }
        (Work::Renames(current), Work::Renames(incoming)) => {
            let mut overflow = paths(&mut current.paths, incoming.paths);
            current.interrupted |= incoming.interrupted;
            for event in incoming.events {
                if current.events.iter().any(|(order, _)| *order == event.0) {
                    continue;
                }
                if current.events.len() < MAX_RENAMES {
                    current.events.push(event);
                } else {
                    overflow = true;
                }
            }
            current.events.sort_by_key(|(order, _)| *order);
            overflow
        }
    }
}

impl Changes {
    fn normalized(&self) -> DirectoryResult<(Vec<DirectoryPath>, Vec<DirectoryEntryInfo>)> {
        let mut retired = Vec::new();
        let mut destinations: Vec<DirectoryEntryInfo> = Vec::new();
        for (_, receipt) in &self.events {
            let source = &receipt.source.relative;
            let destination = &receipt.entry.entry.relative;
            if !retired.contains(source) {
                retired.push(source.clone());
            }
            for prior in &mut destinations {
                if let Some(mapped) =
                    index::replace_prefix(&prior.entry.relative, source, destination)
                        .map_err(error)?
                {
                    prior.entry.relative = mapped;
                }
            }
            destinations.retain(|prior| prior.entry.relative != *destination);
            destinations.push(receipt.entry.clone());
        }
        Ok((retired, destinations))
    }
}

impl Shared {
    fn inspect_renamed(
        &self,
        job: &Job,
        expected: &DirectoryEntryInfo,
    ) -> DirectoryResult<DirectoryEntryInfo> {
        self.fresh(job)?;
        let current = self.fs.inspect_entry(&job.root, &expected.entry.relative)?;
        if current.identity != expected.identity || current.entry.kind != expected.entry.kind {
            return Err(DirectoryError::new(
                "changed_on_disk",
                "The renamed folder was replaced; refresh local files.",
            ));
        }
        Ok(current)
    }

    pub(super) fn rename_subtrees(&self, job: &Job, changes: &Changes) -> DirectoryResult<bool> {
        // Exact observations cannot run after staging: they deliberately cancel
        // older scan tokens. Preserve them first, then begin scoped staging.
        let mut incomplete = self.observations(job, &changes.paths)?;
        let (retired, expected) = changes.normalized()?;
        for destination in &expected {
            self.inspect_renamed(job, destination)?;
        }
        let token = self.publish(job, |db| {
            let token = db.begin_scan(&spec(&job.root))?;
            if changes.interrupted || incomplete {
                db.mark_incomplete(job.root.id)?;
            }
            Ok(token)
        })?;
        let result = (|| {
            let mut scopes = Vec::new();
            for destination in &expected {
                // A parent rename already scans its descendants. Still retain
                // every receipt identity for the final acknowledgement check.
                let covered = expected.iter().any(|other| {
                    other.entry.relative != destination.entry.relative
                        && index::path_within(&destination.entry.relative, &other.entry.relative)
                            .unwrap_or(false)
                });
                if covered {
                    continue;
                }
                let current = self.inspect_renamed(job, destination)?;
                let partial = self.collect_tree(
                    job,
                    &token,
                    DirectoryListing {
                        entries: vec![current.entry],
                    },
                )?;
                incomplete |= partial;
                scopes.push((destination.entry.relative.clone(), !partial));
            }
            self.validate_staged(job, &token)?;
            for destination in &expected {
                self.inspect_renamed(job, destination)?;
            }
            self.fresh(job)?;
            let (published, root_incomplete) = self.publish(job, |db| {
                let published = db.complete_scoped_scan(&token, &retired, &scopes)?;
                let root_incomplete = db
                    .progress(job.root.workspace)?
                    .into_iter()
                    .find(|root| root.root == job.root.id)
                    .is_none_or(|root| root.incomplete);
                Ok((published, root_incomplete))
            })?;
            if !published {
                return Err(worker::cancelled());
            }
            Ok(incomplete || root_incomplete)
        })();
        if result.is_err() {
            let _ = lock(&self.db).and_then(|db| db.cancel_scan(&token).map_err(error));
        }
        result
    }
}
