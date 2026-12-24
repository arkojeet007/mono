// SPDX-License-Identifier: MPL-2.0

//! The host owns the mutation, so closing its source window cannot lose an ack.
use super::*;
use koru_api_client::directory_roots::{
    DirectoryRootId, DirectoryRootsSnapshot, READ_SCOPE, RemoveDirectoryRoot, WRITE_SCOPE,
};

#[derive(Clone, Copy)]
struct Request {
    operation: u64,
    source: WindowId,
    workspace: WorkspaceId,
    root: DirectoryRootId,
    revision: u64,
}
impl Request {
    fn transition(&self) -> crate::RuntimeTransition {
        crate::RuntimeTransition::RemoveDirectoryRoot {
            operation: self.operation,
            root: self.root,
        }
    }
    fn matches_workspace(&self, workspace: Option<WorkspaceId>) -> bool {
        workspace == Some(self.workspace)
    }
}
struct Job {
    request: Request,
    receive: mpsc::Receiver<Result<DirectoryRootsSnapshot, String>>,
}
struct Completion {
    request: Request,
    result: Result<DirectoryRootsSnapshot, String>,
}
impl Completion {
    fn apply_settings(&self, settings: &mut crate::settings::Settings) {
        if self.result.is_ok() {
            settings.forget_directory_root(self.request.root);
        }
    }
}
#[derive(Default)]
pub(super) struct State {
    next: u64,
    pending: Option<Request>,
    job: Option<Job>,
}
impl State {
    pub(super) fn running(&self) -> bool {
        self.job.is_some()
    }
    /// Completion belongs to the host, independently of the originating pane.
    /// Empty means keep polling; disconnect is a terminal error, not success.
    fn take_completed(&mut self) -> Option<Completion> {
        let job = self.job.as_ref()?;
        let result = match job.receive.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(koru_i18n::t(koru_i18n::current(), koru_i18n::Key::DirectoryUnavailable).into())
            }
        };
        let job = self.job.take().expect("borrowed above");
        Some(Completion {
            request: job.request,
            result,
        })
    }
}

impl<H: Host> App<H> {
    pub(super) fn request_directory_removal(
        &mut self,
        source: WindowId,
        workspace: WorkspaceId,
        root: DirectoryRootId,
        revision: u64,
    ) {
        if self.directory_removal.running()
            || self.directory_mutations.running()
            || self.directory_access.running()
        {
            self.report_and_foreground(
                source,
                ErrorReport::new(
                    koru_i18n::t(koru_i18n::current(), koru_i18n::Key::DirectoryRemove),
                    koru_i18n::t(koru_i18n::current(), koru_i18n::Key::DirectoryRemovalBusy),
                ),
            );
            return;
        }
        if !self.runtime.live_workspace || self.runtime.current != workspace {
            self.directory_removal_unavailable(source);
            return;
        }
        self.directory_removal.next = self
            .directory_removal
            .next
            .checked_add(1)
            .expect("directory removal IDs exhausted");
        let operation = self.directory_removal.next;
        self.directory_removal.pending = Some(Request {
            operation,
            source,
            workspace,
            root,
            revision,
        });
        self.resume_directory_removal(operation, root);
    }

    pub(super) fn resume_directory_removal(&mut self, operation: u64, root: DirectoryRootId) {
        let Some(request) = self
            .directory_removal
            .pending
            .filter(|request| request.operation == operation && request.root == root)
        else {
            return;
        };
        if !request.matches_workspace(self.runtime.live_workspace.then_some(self.runtime.current)) {
            self.directory_removal.pending = None;
            if self.pending_runtime_transition == Some(request.transition()) {
                self.pending_runtime_transition = None;
                for pane in self.panes.values_mut() {
                    pane.view.cancel_runtime_transition();
                    pane.window.request_redraw();
                }
            }
            self.directory_removal_unavailable(request.source);
            return;
        }
        let transition = request.transition();
        if self.defer_runtime_transition(transition) {
            return;
        }
        self.directory_removal.pending = None;
        for pane in self.panes.values_mut() {
            pane.view.prepare_directory_removal(operation, root);
        }
        let gateway_root = self.gateway_root.clone();
        let (send, receive) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("directory-remove".into())
            .spawn(move || {
                let result = (|| {
                    if cfg!(test) {
                        return Err("directory removal transport disabled in unit tests".into());
                    }
                    let client = match gateway_root {
                        Some(path) => koru_api_client::Client::connect_at_first_party(
                            koru_channel::segment(),
                            &path,
                            &[READ_SCOPE, WRITE_SCOPE],
                        ),
                        None => koru_api_client::Client::connect_first_party(
                            koru_channel::segment(),
                            &[READ_SCOPE, WRITE_SCOPE],
                        ),
                    }
                    .map_err(|error| error.to_string())?;
                    client
                        .directory_roots()
                        .remove(&RemoveDirectoryRoot {
                            id: root,
                            expected_revision: request.revision,
                        })
                        .map_err(|error| error.to_string())
                })();
                let _ = send.send(result);
            });
        match worker {
            Ok(_) => self.directory_removal.job = Some(Job { request, receive }),
            Err(error) => self.finish_directory_removal(request, Err(error.to_string())),
        }
    }

    pub(super) fn cancel_directory_removal(&mut self, transition: crate::RuntimeTransition) {
        if let crate::RuntimeTransition::RemoveDirectoryRoot { operation, root } = transition {
            if self
                .directory_removal
                .pending
                .is_some_and(|request| request.operation == operation && request.root == root)
            {
                self.directory_removal.pending = None;
            }
        }
    }

    fn directory_removal_unavailable(&mut self, source: WindowId) {
        self.report_and_foreground(
            source,
            ErrorReport::new(
                koru_i18n::t(koru_i18n::current(), koru_i18n::Key::DirectoryRemove),
                koru_i18n::t(koru_i18n::current(), koru_i18n::Key::DirectoryUnavailable),
            ),
        );
    }

    pub(super) fn poll_directory_removal(&mut self) {
        if let Some(completed) = self.directory_removal.take_completed() {
            self.finish_directory_removal(completed.request, completed.result);
        }
    }

    fn finish_directory_removal(
        &mut self,
        request: Request,
        result: Result<DirectoryRootsSnapshot, String>,
    ) {
        let completed = Completion { request, result };
        completed.apply_settings(&mut self.runtime.settings);
        match completed.result {
            Ok(snapshot) => {
                for pane in self.panes.values_mut() {
                    pane.view.finish_directory_removal(
                        request.operation,
                        request.root,
                        Some(snapshot.clone()),
                    );
                    pane.window.request_redraw();
                }
            }
            Err(error) => {
                for pane in self.panes.values_mut() {
                    pane.view
                        .finish_directory_removal(request.operation, request.root, None);
                    pane.window.request_redraw();
                }
                self.report_and_foreground(
                    request.source,
                    ErrorReport::new(
                        koru_i18n::t(koru_i18n::current(), koru_i18n::Key::DirectoryError),
                        error,
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
