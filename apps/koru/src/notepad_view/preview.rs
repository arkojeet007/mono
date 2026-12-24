// SPDX-License-Identifier: MPL-2.0

//! **A file opened from outside the workspace, shown read-only** (the user's
//! note of 2026-12-03).
//!
//! *Open with Koru* on a text file that no attached folder holds opens it
//! here, under a banner — "Read-only preview of NAME" — that offers what
//! the file can become: a Koru document, a copy in one of the workspace's
//! attached folders, or a file of the workspace. Nothing is written until one
//! of those is chosen, so the preview has nothing to save; the container
//! reads the file from disk on a worker, as it reads an attached one through
//! the Store.

use std::path::{Path, PathBuf};

use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::{Action, NotepadView};

pub(super) struct Preview {
    pub(super) path: PathBuf,
    /// Whether an importer turns this file into a Koru document.
    pub(super) convert: bool,
    /// Whether the workspace in front has an attached folder to add it to.
    pub(super) folders: bool,
}

/// What a preview offers, in the banner's order.
pub(super) const ACTIONS: [Action; 3] = [Action::Convert, Action::AddToFolder, Action::ImportFile];

/// Keys that read a preview without changing it: moving the caret and the
/// selection, copying, and selecting everything.
pub(super) fn reads_only(key: &Key, mods: ModifiersState) -> bool {
    match key {
        Key::Named(
            NamedKey::ArrowUp
            | NamedKey::ArrowDown
            | NamedKey::ArrowLeft
            | NamedKey::ArrowRight
            | NamedKey::Home
            | NamedKey::End
            | NamedKey::PageUp
            | NamedKey::PageDown
            | NamedKey::Escape,
        ) => true,
        Key::Character(c) => {
            (mods.control_key() || mods.super_key())
                && !mods.alt_key()
                && matches!(c.to_lowercase().as_str(), "c" | "a")
        }
        _ => false,
    }
}

impl NotepadView {
    /// A read-only preview of the file at `path`, which no attached folder
    /// holds. `convert` says whether an importer makes it a Koru document.
    pub fn preview(path: PathBuf, convert: bool) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().into_owned();
        // No attached folder holds it, so its target names none: the nil
        // root no catalog has, never saved with the session (see
        // `can_restore_target`) and never read through the Store.
        let target = koru_api_client::directory_roots::DirectoryTarget {
            root: koru_api_client::directory_roots::DirectoryRootId::from_uuid(uuid::Uuid::nil()),
            relative: koru_api_client::directory_roots::DirectoryPath::from_path(Path::new(&name)),
        };
        let mut view = Self::loading(target, name);
        view.preview = Some(Preview {
            path,
            convert,
            folders: false,
        });
        Some(view)
    }

    /// The file on disk this tab previews, if it is a preview.
    pub fn preview_path(&self) -> Option<&Path> {
        self.preview.as_ref().map(|preview| preview.path.as_path())
    }

    pub fn is_preview(&self) -> bool {
        self.preview.is_some()
    }

    /// Whether the workspace in front has an attached folder, so *Add to
    /// folder* has somewhere to go. The container says so as it changes.
    pub fn set_preview_folders(&mut self, available: bool) -> bool {
        match &mut self.preview {
            Some(preview) if preview.folders != available => {
                preview.folders = available;
                true
            }
            _ => false,
        }
    }

    /// What this preview offers now, in the banner's order.
    pub fn preview_actions(&self) -> Vec<Action> {
        if self.preview.is_none() {
            return Vec::new();
        }
        ACTIONS
            .into_iter()
            .filter(|action| self.enabled(*action))
            .collect()
    }

    pub(super) fn preview_enabled(&self, action: Action) -> bool {
        let Some(preview) = &self.preview else {
            return false;
        };
        match action {
            Action::Convert => preview.convert,
            Action::AddToFolder => preview.folders && self.buffer.is_some(),
            Action::ImportFile => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
