// SPDX-License-Identifier: MPL-2.0

//! **What Bots and agents may do in an attached folder**, set from the
//! folder's menu: *Read*, or *Read and write*.
//!
//! The host owns the change, as it owns a folder's removal: the window that
//! asked can close without losing the answer, and every window is given the
//! registry the change left, so none of them goes on showing the old choice
//! or asks for a later change against a revision that has passed.
use super::*;
use koru_api_client::directory_roots::{
    DirectoryMcpAccess, DirectoryRootId, DirectoryRootsSnapshot, READ_SCOPE,
    SetDirectoryRootAccess, WRITE_SCOPE,
};

struct Job {
    source: WindowId,
    receive: mpsc::Receiver<Result<DirectoryRootsSnapshot, String>>,
}

#[derive(Default)]
pub(super) struct State {
    job: Option<Job>,
}

impl State {
    pub(super) fn running(&self) -> bool {
        self.job.is_some()
    }

    /// Empty means keep polling; a worker that went away without an answer
    /// is a failure, never a change that is assumed to have happened.
    fn take_completed(&mut self) -> Option<(WindowId, Result<DirectoryRootsSnapshot, String>)> {
        let job = self.job.as_ref()?;
        let result = match job.receive.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(words(koru_i18n::Key::DirectoryUnavailable))
            }
        };
        let job = self.job.take().expect("borrowed above");
        Some((job.source, result))
    }
}

fn words(key: koru_i18n::Key) -> String {
    koru_i18n::t(koru_i18n::current(), key).into()
}

impl<H: Host> App<H> {
    pub(super) fn set_directory_root_access(
        &mut self,
        source: WindowId,
        workspace: WorkspaceId,
        root: DirectoryRootId,
        access: DirectoryMcpAccess,
    ) {
        // One change to the registry at a time: a removal and this one both
        // answer with the whole registry, and the later answer would win.
        if self.directory_access.running() || self.directory_removal.running() {
            self.finish_directory_access(source, Err(words(koru_i18n::Key::DirectoryMutationBusy)));
            return;
        }
        if !self.runtime.live_workspace || self.runtime.current != workspace {
            self.finish_directory_access(source, Err(words(koru_i18n::Key::DirectoryUnavailable)));
            return;
        }
        let gateway_root = self.gateway_root.clone();
        let (send, receive) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("directory-access".into())
            .spawn(move || {
                let result = (|| {
                    if cfg!(test) {
                        return Err("directory access transport disabled in unit tests".into());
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
                        .set_access(&SetDirectoryRootAccess { id: root, access })
                        .map_err(|error| error.to_string())
                })();
                let _ = send.send(result);
            });
        match worker {
            Ok(_) => self.directory_access.job = Some(Job { source, receive }),
            Err(error) => self.finish_directory_access(source, Err(error.to_string())),
        }
    }

    pub(super) fn poll_directory_access(&mut self) {
        if let Some((source, result)) = self.directory_access.take_completed() {
            self.finish_directory_access(source, result);
        }
    }

    fn finish_directory_access(
        &mut self,
        source: WindowId,
        result: Result<DirectoryRootsSnapshot, String>,
    ) {
        match result {
            Ok(snapshot) => {
                for pane in self.panes.values_mut() {
                    pane.view.directory_roots_changed(&snapshot);
                    pane.window.request_redraw();
                }
            }
            Err(error) => self.report_and_foreground(
                source,
                ErrorReport::new(words(koru_i18n::Key::DirectoryMcpAccessFailed), error),
            ),
        }
    }
}

#[cfg(test)]
mod tests;
