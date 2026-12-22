// SPDX-License-Identifier: MPL-2.0

//! On-demand artifact reads shared by the anchored menu and the side pane.
//! Each opening owns its receivers. Switching targets drops the old receivers
//! before a page or a download can update the next surface.

mod access;
mod draw;

use super::*;
use koru_ai_core::{
    ChatAttachmentId,
    bots::references::{
        ArtifactCursor, ArtifactKind, ReferenceArtifact as Artifact, ThreadArtifact,
    },
};
use koru_draw::{el::TextCache, geometry::Rect};
use koru_editor::{Editing, assignments::Split};
use koru_i18n::{Lang, fill, t};
use koru_ui::media_viewer::ViewerImage;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Gallery {
    owner: Option<(u64, Option<WorkspaceId>)>,
    summaries: HashMap<Uuid, ReferenceSummary>,
    popup: Option<Box<Popup>>,
    pub(super) split_focus: Option<u64>,
}

struct Popup {
    owner: (u64, Option<WorkspaceId>),
    anchor: Rect,
    list: List,
}

struct Page {
    items: Vec<ThreadArtifact>,
    next: Option<ArtifactCursor>,
}

struct Download {
    name: String,
    bytes: Arc<Vec<u8>>,
    preview: Option<Arc<ViewerImage>>,
    lines: Option<Vec<String>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Row {
    Thread,
    Item(usize),
    More,
    Retry,
}

pub(super) struct List {
    thread: ChatId,
    nonce: Uuid,
    bot: Option<String>,
    avatar: Option<u8>,
    total: u64,
    updated: HashMap<Uuid, i64>,
    items: Vec<Artifact>,
    authors: HashMap<Uuid, (String, bool)>,
    next: Option<ArtifactCursor>,
    page: Pending<Page>,
    open: Pending<Download>,
    requested: Option<Artifact>,
    error: Option<Key>,
    offset: usize,
    visible: usize,
    focus: Option<Row>,
    hot: Option<Row>,
    area: Option<Rect>,
    hits: Vec<(Row, Rect, String)>,
    cache: TextCache,
}

fn failure(key: Key) -> Key {
    match key {
        Key::AssignDenied => Key::AssignmentArtifactDenied,
        Key::AssignOffline => key,
        _ => Key::AssignmentArtifactUnavailable,
    }
}

impl List {
    fn new(thread: ChatId, bot: Option<String>) -> Self {
        let focus = bot.as_ref().map(|_| Row::Thread);
        Self {
            thread,
            bot,
            avatar: None,
            total: 0,
            updated: HashMap::new(),
            nonce: Uuid::new_v4(),
            items: vec![],
            authors: HashMap::new(),
            next: None,
            page: None,
            open: None,
            requested: None,
            error: None,
            offset: 0,
            visible: 1,
            focus,
            hot: None,
            area: None,
            hits: vec![],
            cache: Default::default(),
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.page.is_some() || self.open.is_some()
    }

    fn fetch(&mut self) {
        if self.pending() {
            return;
        }
        self.error = None;
        self.requested = None;
        let thread = self.thread;
        let before = self.next;
        self.page = background(move |client| {
            let Response::ThreadArtifacts { items, next } = client
                .ai()
                .bot_thread(&Command::ThreadArtifacts {
                    thread,
                    before,
                    limit: 32,
                })
                .map_err(|e| work::failure(&e.code))?
            else {
                return Err(Key::AssignUnavailable);
            };
            if items.len() > 32 || next.is_some() && (before == next || items.is_empty()) {
                return Err(Key::AssignUnavailable);
            }
            Ok(Page { items, next })
        });
    }

    fn download(&mut self, item: Artifact) {
        if self.pending() {
            return;
        }
        self.error = None;
        self.requested = Some(item.clone());
        let thread = self.thread;
        self.open = background(move |client| {
            let attachment =
                ChatAttachmentId::from_uuid(item.attachment_id.ok_or(Key::AssignUnavailable)?);
            let bytes = client
                .ai()
                .artifact_bytes(thread, attachment)
                .map_err(|e| work::failure(&e.code))?;
            Ok(Download::prepare(item, bytes))
        });
    }

    fn receive(&mut self) -> (bool, Option<Download>) {
        if let Some(page) = poll(&mut self.page) {
            let previous = self.items.len();
            match page {
                Err(key) => self.error = Some(failure(key)),
                Ok(Page { items, next }) => {
                    self.next = next;
                    for item in items {
                        self.updated.insert(item.id, item.updated_at_ms);
                        if !item.bot_name_snapshot.is_empty() {
                            self.authors
                                .insert(item.id, (item.bot_name_snapshot, item.bot.is_none()));
                        }
                        let resolved = Artifact {
                            id: item.id,
                            kind: item.kind,
                            title: item.title,
                            document_id: item.document_id,
                            workspace_id: item.workspace_id,
                            attachment_id: item.attachment_id,
                        };
                        if let Some(known) = self.items.iter_mut().find(|a| a.id == item.id) {
                            *known = resolved;
                        } else {
                            self.items.push(resolved);
                        }
                    }
                    if self.items.len() > previous && (previous > 0 || self.bot.is_none()) {
                        self.focus = Some(Row::Item(previous));
                    }
                }
            }
            self.hits.clear();
            return (true, None);
        }
        if let Some(open) = poll(&mut self.open) {
            return match open {
                Ok(download) => {
                    self.requested = None;
                    (true, Some(download))
                }
                Err(key) => {
                    self.error = Some(failure(key));
                    self.focus = Some(Row::Retry);
                    self.offset = (self.items.len() + 1).saturating_sub(self.visible.max(1));
                    (true, None)
                }
            };
        }
        (false, None)
    }
}

impl Download {
    fn prepare(item: Artifact, bytes: Vec<u8>) -> Self {
        // Treat the title as a display suggestion only. A primary summary
        // can end in the middle of an extension. Never open it via the OS.
        let mut name = koru_ai_core::attachments::sanitize_file_name(&item.title);
        if name.len() >= 117 || !name.contains('.') {
            name.push_str(".bin");
        }
        let mut preview = None;
        if item.kind == ArtifactKind::Image {
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(16384);
            limits.max_image_height = Some(16384);
            limits.max_alloc = Some(256 * 1024 * 1024);
            preview = ViewerImage::decode(&bytes, limits).map(Arc::new);
        }
        let lines = if preview.is_none() {
            let head = &bytes[..bytes.len().min(512 * 1024)];
            std::str::from_utf8(head)
                .ok()
                .filter(|s| !s.contains('\0'))
                .map(|s| {
                    s.lines()
                        .take(4096)
                        .map(|line| line.chars().take(2048).collect())
                        .collect()
                })
        } else {
            None
        };
        Self {
            name,
            bytes: Arc::new(bytes),
            preview,
            lines,
        }
    }
}

fn title(item: &Artifact, titles: &HashMap<String, String>, lang: Lang) -> String {
    item.document_id
        .and_then(|id| titles.get(&id.to_string()))
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| (!item.title.trim().is_empty()).then_some(item.title.as_str()))
        .unwrap_or(t(lang, Key::AssignmentUntitledDocument))
        .to_owned()
}

impl Slot {
    pub(crate) fn artifact_popup(&self) -> bool {
        self.gallery.popup.is_some()
    }
    #[cfg(test)]
    pub(crate) fn showing_artifacts(&self) -> bool {
        self.current.as_ref().is_some_and(|p| p.list.is_some())
    }
    pub(super) fn artifact_pending(&self) -> bool {
        if let Some(popup) = &self.gallery.popup {
            return popup.list.pending();
        }
        self.current
            .as_ref()
            .and_then(|p| p.list.as_ref())
            .is_some_and(|l| l.pending())
    }
    fn list(&self, popup: bool) -> Option<&List> {
        if popup {
            Some(&self.gallery.popup.as_ref()?.list)
        } else {
            self.current.as_ref()?.list.as_deref()
        }
    }
    fn list_mut(&mut self, popup: bool) -> Option<&mut List> {
        if popup {
            Some(&mut self.gallery.popup.as_mut()?.list)
        } else {
            self.current.as_mut()?.list.as_deref_mut()
        }
    }
}

impl MainView {
    fn artifact_owner(&self) -> (u64, Option<WorkspaceId>) {
        (self.tabs().active_tab().id, self.current_workspace())
    }

    pub(crate) fn remember_assignment_summaries(&mut self, summaries: &[ReferenceSummary]) {
        let owner = self.artifact_owner();
        let g = &mut self.assignment_slot.gallery;
        if g.owner != Some(owner) {
            g.split_focus = None;
        }
        g.owner = Some(owner);
        g.summaries.clear();
        g.summaries.extend(
            summaries
                .iter()
                .filter(|s| matches!(s.target, ReferenceTarget::Conversation { .. }))
                .map(|s| (s.target.thread().as_uuid(), s.clone())),
        );
    }

    pub(crate) fn assignment_summary(&self, thread: Uuid) -> Option<&ReferenceSummary> {
        if self.page_owner_current()
            && let Some(current) = self.assignment_slot.current.as_ref()
            && current.thread.is_some_and(|id| id.as_uuid() == thread)
            && let Some(summary) = current.summary()
        {
            return Some(summary);
        }
        let g = &self.assignment_slot.gallery;
        if g.owner != Some(self.artifact_owner()) {
            // A pinned page can retain a different workspace from Explore.
            return self.page_summary(thread);
        }
        g.summaries.get(&thread)
    }
    pub(crate) fn assignment_primary_title(&self, thread: Uuid) -> Option<String> {
        Some(title(
            self.assignment_summary(thread)?.primary_artifact.as_ref()?,
            &self.entity_titles,
            crate::format::lang(),
        ))
    }

    pub(crate) fn drain_assignment_artifact(&mut self) -> bool {
        let split = if let TabView::Tasks(tasks) = self.active_view() {
            tasks.take_artifact_open()
        } else {
            None
        }
        .or_else(|| {
            let offset = self
                .tabs()
                .active_tab()
                .view
                .tasks()
                .and_then(|tasks| tasks.assignment_note())
                .map(|(_, _, offset, _)| offset);
            let mut split = self
                .active_editing_leaf()
                .and_then(Editing::take_wants_artifact_open)?;
            if let Some((x, y)) = offset {
                for rect in [&mut split.bot, &mut split.artifact] {
                    rect.x += x;
                    rect.y += y;
                }
            }
            Some(split)
        });
        let Some(split) = split else {
            return false;
        };
        self.activate_artifact_half(split)
    }

    fn activate_artifact_half(&mut self, split: Split) -> bool {
        let v = self.focused_view_rect();
        let mut anchor = split.artifact;
        anchor.x += v.x;
        anchor.y += v.y;
        self.request_artifact(split.thread, Some(anchor))
    }

    pub(crate) fn open_assignment_artifact(&mut self, thread: Uuid) -> bool {
        self.request_artifact(thread, None)
    }

    pub(in crate::mainview) fn request_artifact(
        &mut self,
        thread: Uuid,
        anchor: Option<Rect>,
    ) -> bool {
        let Some(summary) = self.assignment_summary(thread) else {
            return false;
        };
        let Some(item) = summary.primary_artifact.clone() else {
            return false;
        };
        let show_list = anchor.is_some();
        let name = summary
            .participants
            .first()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| summary.title.clone());
        if !show_list && item.kind == ArtifactKind::Document {
            return self.open_artifact_document(&item);
        }
        let mut list = List::new(ChatId::from_uuid(thread), Some(name));
        list.avatar = summary.participants.first().and_then(|p| p.avatar);
        list.total = summary.artifact_count;
        if show_list {
            list.fetch();
        } else {
            list.download(item);
        }
        self.assignment_slot.gallery.popup = Some(Box::new(Popup {
            owner: self.artifact_owner(),
            anchor: anchor.unwrap_or(Rect::new(self.pointer.0, self.pointer.1, 0., 0.)),
            list,
        }));
        true
    }

    fn open_artifact_document(&mut self, item: &Artifact) -> bool {
        let Some(document) = item.document_id else {
            return false;
        };
        self.open_document_target(
            DocumentTarget {
                document: DocumentId::from_uuid(document),
                node: None,
            },
            OpenWhere::NewTab,
        )
    }

    pub(crate) fn show_assignment_thread(&mut self) -> bool {
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        if p.list.take().is_some() {
            p.header.invalidate();
        }
        p.header.focus = None;
        true
    }

    pub(super) fn show_assignment_artifacts(&mut self) -> bool {
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        if p.summary().is_none_or(|s| s.artifact_count == 0) {
            return false;
        }
        if p.list.is_none() {
            let Some(thread) = p.thread else { return false };
            let mut list = List::new(thread, None);
            list.fetch();
            p.list = Some(Box::new(list));
            p.header.invalidate();
        }
        p.header.focus = None;
        true
    }

    pub(super) fn maintain_assignment_artifacts(&mut self) -> bool {
        let mut changed = false;
        if self
            .assignment_slot
            .gallery
            .popup
            .as_ref()
            .is_some_and(|p| p.owner != self.artifact_owner())
        {
            self.assignment_slot.gallery.popup = None;
            changed = true;
        }
        for popup in [true, false] {
            if !popup && self.assignment_slot.artifact_popup() {
                continue;
            }
            let Some(list) = self.assignment_slot.list_mut(popup) else {
                continue;
            };
            let (ready, download) = list.receive();
            changed |= ready;
            if let Some(Download {
                name,
                bytes,
                preview,
                lines,
            }) = download
            {
                self.assignment_slot.gallery.popup = None;
                if let Some(image) = preview {
                    self.open_artifact_image(name, bytes, image);
                } else {
                    self.file_preview = Some(crate::mainview::file_preview::FilePreview::artifact(
                        name, bytes, lines,
                    ));
                }
                break;
            }
        }
        changed
    }

    fn activate_artifact_row(&mut self, popup: bool, row: Row) -> bool {
        let Some(list) = self.assignment_slot.list_mut(popup) else {
            return false;
        };
        let thread = list.thread;
        if row != Row::Thread && list.pending() {
            return true;
        }
        match row {
            Row::Thread => {
                self.assignment_slot.gallery.popup = None;
                self.open_assignment_chat(thread)
            }
            Row::More => {
                list.fetch();
                true
            }
            Row::Retry => {
                if let Some(item) = list.requested.clone() {
                    list.download(item);
                } else {
                    list.fetch();
                }
                true
            }
            Row::Item(index) => {
                let Some(item) = list.items.get(index).cloned() else {
                    return false;
                };
                if item.kind == ArtifactKind::Document {
                    self.assignment_slot.gallery.popup = None;
                    self.open_artifact_document(&item)
                } else {
                    list.download(item);
                    true
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
