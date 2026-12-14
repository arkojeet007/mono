// SPDX-License-Identifier: MPL-2.0

//! Workspace files use the same modal media viewer as chat pictures.
use super::{MainView, PaneRequest, file_preview};
use koru_core::{DocumentId, WorkspaceId};
use koru_ui::media_viewer::{ActionSet, MediaViewer, Outcome, Stage, ViewerImage, ViewerOptions};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct FileImages {
    artifact: Option<(String, Arc<Vec<u8>>)>,
    saving: Option<file_preview::Save>,
    pub viewer: Option<MediaViewer>,
    file: Option<DocumentId>,
    pending: Option<(DocumentId, Option<WorkspaceId>)>,
}

impl FileImages {
    pub(super) fn save_deadline(&self) -> Option<std::time::Instant> {
        self.saving
            .as_ref()
            .map(|_| std::time::Instant::now() + std::time::Duration::from_millis(50))
    }
}

impl MainView {
    /// An accepted Save As can finish after the viewer closes.
    pub(super) fn maintain_artifact_image_save(&mut self) -> bool {
        let Some(result) = file_preview::poll_save(&mut self.file_images.saving) else {
            return false;
        };
        let key = if result.is_ok() {
            koru_i18n::Key::BotsSaved
        } else {
            koru_i18n::Key::AssignmentArtifactSaveFailed
        };
        koru_workspace_host::View::show_notice(
            self,
            koru_i18n::t(crate::format::lang(), key).into(),
        )
    }

    pub(crate) fn open_artifact_image(
        &mut self,
        name: String,
        bytes: Arc<Vec<u8>>,
        image: Arc<ViewerImage>,
    ) {
        self.file_images = FileImages {
            artifact: Some((name.clone(), bytes)),
            saving: self.file_images.saving.take(),
            viewer: Some(MediaViewer::open(
                Stage::Bitmap { image },
                ViewerOptions {
                    actions: ActionSet::DIAGRAM,
                    title: name,
                },
                self.viewport,
            )),
            ..Default::default()
        };
    }

    pub(super) fn begin_file_image(&mut self, file: DocumentId) -> bool {
        self.file_images.pending = Some((file, self.current_workspace()));
        true
    }

    pub(super) fn receive_file_image(
        &mut self,
        file: DocumentId,
        name: String,
        image: Arc<ViewerImage>,
    ) -> bool {
        if self.file_images.pending != Some((file, self.current_workspace())) {
            return false;
        }
        self.file_images.pending = None;
        self.menu = None;
        self.reveal_file_in_explorer(file);
        self.file_images.file = Some(file);
        self.file_images.artifact = None;
        self.file_images.viewer = Some(MediaViewer::open(
            Stage::Bitmap { image },
            ViewerOptions {
                actions: ActionSet::PICTURE,
                title: name,
            },
            self.viewport,
        ));
        true
    }

    pub(super) fn file_image_input(
        &mut self,
        input: impl FnOnce(&mut MediaViewer) -> Outcome,
    ) -> bool {
        let Some(viewer) = self.file_images.viewer.as_mut() else {
            return false;
        };
        let outcome = input(viewer);
        match outcome {
            Outcome::Close => {
                self.file_images.artifact = None;
                self.file_images.viewer = None;
                self.file_images.file = None;
                self.file_images.pending = None;
            }
            Outcome::SaveAs | Outcome::OpenExternally => {
                if let Some((name, bytes)) = &self.file_images.artifact {
                    if outcome == Outcome::SaveAs && self.file_images.saving.is_none() {
                        self.file_images.saving = file_preview::save_image(name, bytes.clone());
                    }
                    return true;
                }
                if let Some(file) = self.file_images.file {
                    self.ask_pane(if outcome == Outcome::SaveAs {
                        PaneRequest::SaveFile(file)
                    } else {
                        PaneRequest::OpenFileExternally(file)
                    });
                }
            }
            Outcome::Copy => {
                // The suite must not touch the desktop clipboard.
                if !cfg!(test)
                    && let Some(image) = self
                        .file_images
                        .viewer
                        .as_ref()
                        .and_then(MediaViewer::picture)
                {
                    ViewerImage::copy_to_clipboard(image.clone());
                }
            }
            // One workspace file at a time: no gallery is set.
            Outcome::Handled | Outcome::Previous | Outcome::Next => {}
        }
        true
    }
}

#[cfg(test)]
mod tests;
