// SPDX-License-Identifier: MPL-2.0

//! **A Markdown file, read and edited as a page.**
//!
//! A `.md` file opens drawn the way Koru draws a document — headings, lists,
//! boxes, quotes, code, tables — in a private, in-memory workspace nobody
//! owns ([`ResultDocument`], ADR-372): nothing is stored, synced or added to
//! the library. Only what Koru's node model holds is shown; the file is the
//! file, and *Open as plain text* shows all of it.
//!
//! **The file stays the truth.** The text buffer the plain view edits is
//! still the one that is saved, read and compared with the disk; the page is
//! a second way of editing it. While the page holds unsaved edits, it is
//! turned back into text on a worker ([`koru_markdown_view::splice`]): every
//! block nobody edited keeps its bytes, and only edited blocks are written in
//! Koru's spelling. That text goes into the buffer, and the ordinary save
//! writes it — so a conflict, a refused save or the close guard behave
//! exactly as they do for any file.
//!
//! The page is built on a worker too: a request with the buffer's text goes
//! out, and the snapshot that comes back is opened. Until it does, the pane
//! says *Loading*.

use super::{Action, NotepadRequest, NotepadView, Problem};
use crate::result_document::ResultDocument;

/// What the pane does once the page's text is back in the buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    Save,
    SaveCopy,
    ShowPlain,
}

struct Writing {
    request_id: u64,
    /// The page as it stood when it was sent; edits made since stay edits.
    from: loro::VersionVector,
    then: Then,
}

/// The page, and the work in flight for it.
#[derive(Default)]
pub(super) struct Formatted {
    page: Option<ResultDocument>,
    /// The request whose snapshot becomes the page. A later one replaces it.
    building: Option<u64>,
    writing: Option<Writing>,
    /// The version last seen, so each edit is noticed once.
    seen: Option<loro::VersionVector>,
    /// The size the page was last given.
    size: (f32, f32),
}

/// Whether `name` is a Markdown file by its extension.
pub(super) fn is_markdown_name(name: &str) -> bool {
    std::path::Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["md", "markdown", "mdown", "mkd"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

impl NotepadView {
    /// Whether this file is Markdown, and so can be shown as a page.
    pub fn is_markdown(&self) -> bool {
        is_markdown_name(&self.name)
    }

    /// Whether the page, rather than the text, is what the pane shows.
    #[cfg(test)]
    pub fn is_formatted(&self) -> bool {
        self.formatted.is_some()
    }

    /// The menu row that switches view, if this file has two.
    pub fn view_action(&self) -> Option<Action> {
        if self.formatted.is_some() {
            Some(Action::ShowPlain)
        } else if self.is_markdown() {
            Some(Action::ShowFormatted)
        } else {
            None
        }
    }

    pub(super) fn page(&self) -> Option<&ResultDocument> {
        self.formatted.as_ref()?.page.as_ref()
    }

    pub(super) fn page_mut(&mut self) -> Option<&mut ResultDocument> {
        self.formatted.as_mut()?.page.as_mut()
    }

    /// Whether the page holds edits the buffer does not have yet.
    pub(super) fn page_edited(&self) -> bool {
        self.page().is_some_and(ResultDocument::is_edited)
    }

    pub(super) fn page_writing(&self) -> bool {
        self.formatted
            .as_ref()
            .is_some_and(|formatted| formatted.writing.is_some())
    }

    /// Ask for the page to be built from the buffer as it is now.
    pub(super) fn build_page(&mut self) {
        let Some(text) = self.buffer.as_ref().map(|b| b.editor.raw_text().to_owned()) else {
            return;
        };
        let request_id = self.request_id();
        if let Some(formatted) = &mut self.formatted {
            formatted.page = None;
            formatted.writing = None;
            formatted.seen = None;
            formatted.building = Some(request_id);
            self.requests
                .push(NotepadRequest::BuildPage { request_id, text });
        }
    }

    /// The worker's page for `request_id`: opened, or — when the text is not
    /// a document Koru can build — the plain view, which shows everything.
    pub fn apply_page(&mut self, request_id: u64, snapshot: Option<Vec<u8>>) -> bool {
        let Some(formatted) = &mut self.formatted else {
            return false;
        };
        if formatted.building != Some(request_id) {
            return false;
        }
        formatted.building = None;
        match snapshot.and_then(|snapshot| ResultDocument::of(&snapshot, self.preview.is_none())) {
            Some(page) => {
                formatted.seen = Some(page.version());
                formatted.size = (0.0, 0.0);
                formatted.page = Some(page);
            }
            None => self.formatted = None,
        }
        self.layout_revision = self.layout_revision.wrapping_add(1);
        true
    }

    /// Turn the page's edits into the buffer's text on a worker, then `then`.
    fn write_page(&mut self, then: Then) {
        let request_id = self.request_id();
        let Some(base) = self.buffer.as_ref().map(|b| b.editor.raw_text().to_owned()) else {
            return;
        };
        let Some(formatted) = &mut self.formatted else {
            return;
        };
        if formatted.writing.is_some() {
            return;
        }
        let Some(page) = &formatted.page else {
            return;
        };
        let Some(snapshot) = page.snapshot() else {
            self.problem = Some(Problem::Broken(String::new()));
            return;
        };
        formatted.writing = Some(Writing {
            request_id,
            from: page.version(),
            then,
        });
        self.requests.push(NotepadRequest::WritePage {
            request_id,
            base,
            snapshot,
        });
    }

    /// The worker's text for the page: into the buffer, and on with what it
    /// was asked for. `None` when the page would not export — said, and the
    /// edits kept.
    pub fn apply_page_text(&mut self, request_id: u64, text: Option<String>) -> bool {
        let Some(formatted) = &mut self.formatted else {
            return false;
        };
        if formatted
            .writing
            .as_ref()
            .is_none_or(|writing| writing.request_id != request_id)
        {
            return false;
        }
        let writing = formatted.writing.take().expect("checked");
        let Some(text) = text else {
            // The page would not become text: the edits stay, and say so.
            self.problem = Some(Problem::Broken(String::new()));
            return true;
        };
        if let Some(page) = &mut formatted.page {
            page.rebase(writing.from);
        }
        if let Some(b) = &mut self.buffer
            && b.editor.raw_text() != text
        {
            b.editor.set_text(&mut self.engine, &text);
        }
        self.changed();
        match writing.then {
            Then::Save => self.save_buffer(),
            Then::SaveCopy => self.copy_buffer(),
            Then::ShowPlain => {
                self.formatted = None;
                self.layout_revision = self.layout_revision.wrapping_add(1);
            }
        }
        true
    }

    /// *Save*: the page's edits first, when it has any.
    pub(super) fn save_formatted(&mut self) -> bool {
        if self.page_edited() {
            self.write_page(Then::Save);
            true
        } else {
            false
        }
    }

    /// *Save a copy*: the page's edits go into the copy too.
    pub(super) fn copy_formatted(&mut self) -> bool {
        if self.page_edited() {
            self.write_page(Then::SaveCopy);
            true
        } else {
            false
        }
    }

    /// *Open as plain text*: the page's edits carried into the text.
    pub(super) fn show_plain(&mut self) {
        if self.page_edited() {
            self.write_page(Then::ShowPlain);
        } else {
            self.formatted = None;
            self.layout_revision = self.layout_revision.wrapping_add(1);
        }
    }

    /// *Open formatted*: the page built from the text as it is, saved or not.
    pub(super) fn show_formatted(&mut self) {
        self.formatted = Some(Formatted::default());
        self.build_page();
    }

    /// After an input reached the page: an edit marks the buffer as changed,
    /// so a disk read requested before it cannot replace it.
    pub(super) fn page_input(&mut self) {
        let Some(formatted) = &mut self.formatted else {
            return;
        };
        let Some(page) = &formatted.page else {
            return;
        };
        let version = page.version();
        if formatted.seen.as_ref() != Some(&version) {
            formatted.seen = Some(version);
            if let Some(b) = &mut self.buffer {
                b.saved.touch();
            }
            self.layout_revision = self.layout_revision.wrapping_add(1);
            self.schedule_autosave(std::time::Instant::now());
        }
    }

    /// Give the page the pane below the status line — and, once it has a
    /// size to centre in, land on what a search asked for.
    pub(super) fn size_page(&mut self) {
        let size = (
            self.viewport.w,
            (self.viewport.h - self.content_top).max(1.0),
        );
        if let Some(formatted) = &mut self.formatted
            && let Some(page) = &mut formatted.page
        {
            if formatted.size != size {
                formatted.size = size;
                page.set_viewport(size.0, size.1);
            }
            if let Some(text) = self.landing.take() {
                page.reveal_text(&text);
            }
        }
    }

    pub(super) fn draw_page(
        &mut self,
        canvas: &mut vello::Scene,
        images: &koru_draw::ImageCache,
        root: vello::kurbo::Affine,
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        self.size_page();
        let top = self.content_top;
        if let Some(page) = self.page_mut() {
            page.draw(
                canvas,
                images,
                root * vello::kurbo::Affine::translate((0.0, f64::from(top))),
                caret_on,
                (pointer.0, pointer.1 - top),
            );
            self.painted_revision = Some(self.layout_revision);
        }
    }
}

#[cfg(test)]
mod tests;
