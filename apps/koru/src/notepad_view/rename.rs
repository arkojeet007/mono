// SPDX-License-Identifier: MPL-2.0

//! A rename changes the address, never the authored buffer. A queued Save keeps
//! the existing SaveState snapshot captured when the user pressed Save.
use super::*;

pub enum RenameOutcome {
    Moved(DirectoryTarget),
    Unchanged,
    Unconfirmed,
    Detached,
}

pub(super) struct Pending {
    operation: u64,
    status: FileStatus,
    read_intent: Option<ReadIntent>,
    pub(super) queued_save: Option<NotepadRequest>,
}

impl NotepadView {
    pub fn is_renaming(&self) -> bool {
        self.rename.is_some()
    }
    pub fn rename_operation(&self) -> Option<u64> {
        self.rename.as_ref().map(|pending| pending.operation)
    }

    pub fn begin_rename(&mut self, operation: u64) -> bool {
        if let Some(pending) = &self.rename {
            return pending.operation == operation;
        }
        if self.is_saving() || self.root_removed || self.target_unconfirmed {
            return false;
        }
        let read_intent = self.pending_read.take().map(|ticket| ticket.intent);
        self.requests.retain(|request| {
            !matches!(
                request,
                NotepadRequest::Read { .. }
                    | NotepadRequest::ConfirmReload
                    | NotepadRequest::OpenInApp { .. }
            )
        });
        self.rename = Some(Pending {
            operation,
            status: self.status,
            read_intent,
            queued_save: None,
        });
        true
    }

    pub fn finish_rename(&mut self, operation: u64, outcome: RenameOutcome) -> bool {
        if self.rename_operation() != Some(operation) {
            return false;
        }
        let mut pending = self.rename.take().expect("matched operation");
        let outcome = match outcome {
            RenameOutcome::Moved(target) if target.root != self.target.root => {
                RenameOutcome::Unconfirmed
            }
            other => other,
        };
        match outcome {
            RenameOutcome::Moved(target) => {
                let Some(name) = target.relative.to_path_buf().ok().and_then(|path| {
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                }) else {
                    self.fail_rename(pending.queued_save, Disconnect::RenameUnconfirmed);
                    return true;
                };
                self.target = target;
                self.name = name;
                self.status = pending.status;
                if let Some(NotepadRequest::Save { target, .. }) = &mut pending.queued_save {
                    *target = self.target.clone();
                }
                self.release_rename_save(pending.queued_save, pending.read_intent);
            }
            RenameOutcome::Unchanged => {
                self.status = pending.status;
                self.release_rename_save(pending.queued_save, pending.read_intent);
            }
            RenameOutcome::Unconfirmed => {
                self.fail_rename(pending.queued_save, Disconnect::RenameUnconfirmed)
            }
            RenameOutcome::Detached => {
                self.fail_rename(pending.queued_save, Disconnect::RenamedWhileOpening)
            }
        }
        true
    }

    fn release_rename_save(&mut self, queued: Option<NotepadRequest>, intent: Option<ReadIntent>) {
        if let Some(request) = queued {
            self.requests.push(request);
        } else if self.buffer.is_none() && self.status == FileStatus::Loading {
            // begin_rename retired the original loading ticket. Start a new
            // address-bound read rather than leaving a permanently loading tab.
            // Restored tabs use a no-recall Check. A rename must not upgrade
            // that background intent into an explicit hydrating Open.
            self.read(intent.unwrap_or(ReadIntent::Check));
        }
    }

    fn cancel_queued_save(&mut self, queued: Option<NotepadRequest>) {
        if let Some(NotepadRequest::Save { request_id, .. }) = queued {
            if let Some(buffer) = &mut self.buffer {
                buffer.saved.failed(request_id);
            }
        }
    }

    fn fail_rename(&mut self, queued: Option<NotepadRequest>, reason: Disconnect) {
        self.cancel_queued_save(queued);
        self.target_unconfirmed = true;
        self.status = FileStatus::Unavailable;
        self.problem = Some(Problem::Disconnected(reason));
    }

    pub(super) fn abandon_rename(&mut self) {
        if let Some(pending) = self.rename.take() {
            self.cancel_queued_save(pending.queued_save);
        }
    }
}

#[cfg(test)]
mod tests;
