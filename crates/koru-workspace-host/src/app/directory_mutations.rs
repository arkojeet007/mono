// SPDX-License-Identifier: MPL-2.0
//! Native mutations and their receipts outlive their originating window.
use super::*;
use crate::directory_roots::rename::{Mutation, MutationFailure, MutationRequest, MutationResult};
use koru_api_client::directory_roots::{DirectoryTarget, READ_SCOPE, WRITE_SCOPE};
struct Job {
    operation: u64,
    request: MutationRequest,
    receive: mpsc::Receiver<Result<MutationResult, MutationFailure>>,
}
struct Completion {
    operation: u64,
    request: MutationRequest,
    result: Result<MutationResult, MutationFailure>,
}
#[derive(Default)]
pub(super) struct State {
    next: u64,
    job: Option<Job>,
}
impl State {
    pub(super) fn defer_transition(
        &self,
        target: crate::RuntimeTransition,
        pending: &mut Option<crate::RuntimeTransition>,
    ) -> bool {
        if self.rename().is_none() {
            return false;
        }
        *pending = Some(target);
        true
    }
    fn take_completed(&mut self) -> Option<Completion> {
        let job = self.job.as_ref()?;
        let result = match job.receive.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err(MutationFailure {
                message: koru_i18n::t(
                    koru_i18n::current(),
                    koru_i18n::Key::DirectoryRenameUnconfirmed,
                )
                .into(),
                unconfirmed: true,
            }),
        };
        let job = self.job.take().expect("borrowed above");
        Some(Completion {
            operation: job.operation,
            request: job.request,
            result,
        })
    }
    pub(super) fn running(&self) -> bool {
        self.job.is_some()
    }
    pub(super) fn rename(&self) -> Option<(u64, &DirectoryTarget, bool)> {
        let job = self.job.as_ref()?;
        match &job.request.mutation {
            Mutation::Rename { entry, subtree } => Some((job.operation, &entry.source, *subtree)),
            _ => None,
        }
    }
}
fn failure(key: koru_i18n::Key) -> MutationFailure {
    MutationFailure {
        message: koru_i18n::t(koru_i18n::current(), key).into(),
        unconfirmed: false,
    }
}
fn unchanged_failure(code: &str) -> bool {
    matches!(
        code,
        "invalid_request"
            | "permission_denied"
            | "capability_unavailable"
            | "directory_root_unavailable"
            | "changed_on_disk"
            | "already_exists"
            | "not_found"
            | "unsupported_file"
            | "read_only"
            // Refused before the item was touched: it is where it was.
            | "recycle_unavailable"
    )
}
impl<H: Host> App<H> {
    pub(super) fn mutate_directory_entry(&mut self, request: MutationRequest) {
        if self.directory_mutations.running() || self.directory_removal.running() {
            self.finish_directory_mutation(
                0,
                request,
                Err(failure(koru_i18n::Key::DirectoryMutationBusy)),
            );
            return;
        }
        if !self.runtime.live_workspace || request.workspace != self.runtime.current {
            self.finish_directory_mutation(
                0,
                request,
                Err(failure(koru_i18n::Key::DirectoryUnavailable)),
            );
            return;
        }
        self.directory_mutations.next = self
            .directory_mutations
            .next
            .checked_add(1)
            .expect("directory mutation IDs exhausted");
        let operation = self.directory_mutations.next;
        if let Mutation::Rename { entry, subtree } = &request.mutation {
            let mut accepted = true;
            for pane in self.panes.values_mut() {
                accepted &=
                    pane.view
                        .prepare_directory_rename(operation, &entry.source, *subtree, true);
                pane.window.request_redraw();
            }
            if !accepted {
                self.finish_directory_mutation(
                    operation,
                    request,
                    Err(failure(koru_i18n::Key::DirectoryRenameBusy)),
                );
                return;
            }
        }
        let root = self.gateway_root.clone();
        let work = request.clone();
        let (send, receive) = mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name("directory-mutation".into())
            .spawn(move || {
                let result = (|| {
                    if cfg!(test) {
                        return Err(failure(koru_i18n::Key::DirectoryUnavailable));
                    }
                    let scopes = &[READ_SCOPE, WRITE_SCOPE];
                    let client = match root {
                        Some(path) => koru_api_client::Client::connect_at_first_party(
                            koru_channel::segment(),
                            path,
                            scopes,
                        ),
                        None => koru_api_client::Client::connect_first_party(
                            koru_channel::segment(),
                            scopes,
                        ),
                    }
                    .map_err(|e| MutationFailure {
                        message: e.to_string(),
                        unconfirmed: false,
                    })?;
                    if !client
                        .capabilities()
                        .iter()
                        .any(|cap| cap == "directory-mutations")
                    {
                        return Err(failure(koru_i18n::Key::DirectoryMutationUnavailable));
                    }
                    match work.mutation {
                        Mutation::Create(entry) => client
                            .directory_roots()
                            .create_entry(&entry)
                            .map(MutationResult::Created),
                        Mutation::Rename { entry, .. } => client
                            .directory_roots()
                            .rename_entry(&entry)
                            .map(MutationResult::Renamed),
                        Mutation::Recycle { entry, .. } => client
                            .directory_roots()
                            .recycle_entry(&entry)
                            .map(MutationResult::Recycled),
                    }
                    .map_err(|error| MutationFailure {
                        unconfirmed: match &error {
                            koru_api_client::directory_roots::PublicError::Failure(f) => {
                                !unchanged_failure(&f.code)
                            }
                            _ => true,
                        },
                        message: error.to_string(),
                    })
                })();
                let _ = send.send(result);
            });
        match spawn {
            Ok(_) => {
                self.directory_mutations.job = Some(Job {
                    operation,
                    request,
                    receive,
                })
            }
            Err(error) => self.finish_directory_mutation(
                operation,
                request,
                Err(MutationFailure {
                    message: error.to_string(),
                    unconfirmed: false,
                }),
            ),
        }
    }
    fn finish_directory_mutation(
        &mut self,
        operation: u64,
        request: MutationRequest,
        result: Result<MutationResult, MutationFailure>,
    ) {
        if let (Mutation::Rename { entry, subtree }, Err(failure)) = (&request.mutation, &result) {
            if failure.unconfirmed {
                self.runtime
                    .settings
                    .forget_directory_entry(&entry.source, *subtree);
            }
        }
        if let (Mutation::Rename { subtree, .. }, Ok(MutationResult::Renamed(renamed))) =
            (&request.mutation, &result)
        {
            let destination = DirectoryTarget {
                root: renamed.source.root,
                relative: renamed.entry.entry.relative.clone(),
            };
            self.runtime
                .settings
                .remap_directory_entry(&renamed.source, &destination, *subtree);
        }
        // What went to the Recycle Bin is no longer a recent file. An answer
        // that could not be confirmed forgets it too: it may well be gone.
        if let Mutation::Recycle { entry, subtree } = &request.mutation {
            match &result {
                Ok(MutationResult::Recycled(recycled)) => self
                    .runtime
                    .settings
                    .forget_directory_entry(&recycled.target, *subtree),
                Err(failure) if failure.unconfirmed => self
                    .runtime
                    .settings
                    .forget_directory_entry(&entry.target, *subtree),
                _ => {}
            }
        }
        for pane in self.panes.values_mut() {
            pane.view
                .directory_mutation_finished(operation, &request, &result);
            pane.window.request_redraw();
        }
    }
    pub(super) fn poll_directory_mutations(&mut self, event_loop: &ActiveEventLoop) {
        let Some(completed) = self.directory_mutations.take_completed() else {
            return;
        };
        self.finish_directory_mutation(completed.operation, completed.request, completed.result);
        if let Some(transition) = self.pending_runtime_transition {
            self.resume_runtime_transition(transition, event_loop);
        }
    }
}

#[cfg(test)]
mod tests;
