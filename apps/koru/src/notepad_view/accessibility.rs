// SPDX-License-Identifier: MPL-2.0

//! File-pane semantics over the same toolbar targets and prepared text layout
//! used by keyboard/pointer input. The shell supplies pane and tab identity.

use accesskit::{Action as AccessAction, ActionData, Role};
use koru_draw::geometry::Rect;
use koru_workspace_host::accessibility::{
    ControlPart, Occurrence, Scope, SemanticNode, ViewSlot, WindowSlot,
};

use super::{FileStatus, NotepadView, label};

pub(crate) struct Context {
    pub window: WindowSlot,
    pub view: ViewSlot,
    pub tab: u64,
    pub pane: Rect,
    pub scope: Scope,
    pub active: bool,
}

impl Context {
    fn occurrence(&self, part: &'static str) -> Occurrence {
        Occurrence::instance(
            self.window,
            self.view,
            "directory-file",
            self.tab,
            ControlPart::new(part),
        )
    }
    fn bounds(&self, rect: Rect) -> Rect {
        Rect::new(self.pane.x + rect.x, self.pane.y + rect.y, rect.w, rect.h)
    }
}

impl NotepadView {
    /// A modal or tab switch removes its text children from the client's tree.
    /// The next publish must supply them even if their cached layout is valid.
    pub(crate) fn forget_accessibility(&self) {
        self.text_access.borrow_mut().forget_published();
    }

    pub(crate) fn semantics_at(&self, cx: &Context) -> SemanticNode {
        // **The `…`**: the container draws it and opens its menu; a screen
        // reader presses it here, and the menu that opens is the same one.
        let mut children = vec![
            SemanticNode::new(cx.occurrence("menu"), Role::Button)
                .with_label(label(koru_i18n::Key::A11yMoreActions))
                .with_bounds(cx.bounds(self.menu_rect()))
                .with_action(AccessAction::Click),
        ];
        // A page on screen is not the text: the hidden buffer is not offered
        // to be read or edited behind it.
        if let Some(buffer) = self.buffer.as_ref().filter(|_| self.formatted.is_none()) {
            let occurrence = cx.occurrence("editor");
            let mut editor = SemanticNode::new(occurrence, Role::MultilineTextInput)
                .with_label(self.name())
                .with_bounds(cx.bounds(self.text_rect()))
                .with_action(AccessAction::Focus);
            if self.painted_revision == Some(self.layout_revision) {
                let origin = buffer.editor.layout_origin(self.text_rect());
                let blocks = buffer.editor.laid_blocks();
                let (anchor, focus) = buffer.editor.selection();
                let selection = buffer
                    .editor
                    .block_cursor(anchor, false)
                    .zip(buffer.editor.block_cursor(focus, false));
                editor = editor
                    .with_action(AccessAction::SetTextSelection)
                    .with_text(self.text_access.borrow_mut().project(
                        occurrence.node_id(),
                        self.layout_revision,
                        &blocks,
                        selection,
                        (cx.pane.x + origin.0, cx.pane.y + origin.1),
                        cx.bounds(self.text_rect()),
                        cx.active && self.focused,
                        cx.scope,
                    ));
            } else {
                // A resize can be published before drawing prepares its new
                // width. Never cache old geometry under the new revision.
                self.text_access.borrow_mut().forget_published();
            }
            children.push(editor);
        }
        // The words the status row shows, never a blank: a reader asking
        // what state the file is in gets an answer.
        let status = self
            .status_label(std::time::Instant::now())
            .map(|(text, _)| text)
            .unwrap_or_else(|| {
                label(match self.status {
                    FileStatus::Loading => koru_i18n::Key::DirectoryLoading,
                    FileStatus::Unsupported => koru_i18n::Key::FileNotEditableTitle,
                    _ => koru_i18n::Key::DirectorySaved,
                })
            });
        children.push(SemanticNode::new(cx.occurrence("status"), Role::Label).with_label(status));
        if let Some(text) = self.banner_text() {
            children.push(
                SemanticNode::new(cx.occurrence("notice"), Role::Alert)
                    .with_label(text)
                    .announcing(accesskit::Live::Polite),
            );
        }
        if let Some(description) = self.recovery_label() {
            // Presentation-only path labels; actions keep the exact typed path.
            children.push(
                SemanticNode::new(cx.occurrence("recovery"), Role::Label).with_label(description),
            );
        }
        SemanticNode::new(cx.occurrence("root"), Role::Group)
            .with_label(self.name())
            .with_bounds(cx.pane)
            .with_children(children)
    }

    pub(crate) fn accessible_focus(&self, cx: &Context) -> Option<Occurrence> {
        if !cx.active || !self.focused {
            return None;
        }
        self.buffer
            .as_ref()
            .filter(|_| self.formatted.is_none())
            .map(|_| cx.occurrence("editor"))
    }

    pub(crate) fn revise_accessibility(
        &self,
        rev: &mut koru_workspace_host::accessibility::Revision,
    ) {
        rev.u64(self.layout_revision)
            .u64(self.painted_revision.unwrap_or(u64::MAX))
            .str(&self.name)
            .f32(self.viewport.w)
            .f32(self.viewport.h)
            .f32(self.content_top)
            .bool(self.focused)
            .str(self.banner_text().as_deref().unwrap_or(""))
            .bool(self.is_dirty())
            .bool(self.is_saving())
            .u64(self.status as u64);
        rev.str(self.recovery_label().as_deref().unwrap_or(""));
        if let Some(buffer) = &self.buffer {
            let origin = buffer.editor.layout_origin(self.text_rect());
            rev.f32(origin.0).f32(origin.1);
            let (anchor, focus) = buffer.editor.selection();
            // Blocks laid out after the draw add their runs.
            rev.u64(anchor as u64)
                .u64(focus as u64)
                .u64(buffer.editor.laid_out() as u64);
        }
    }

    pub(crate) fn accessible_action(
        &mut self,
        cx: &Context,
        target: Occurrence,
        action: AccessAction,
        data: Option<&ActionData>,
    ) -> bool {
        if !cx.active {
            return false;
        }
        if target == cx.occurrence("editor") && self.buffer.is_some() && self.formatted.is_none() {
            match action {
                AccessAction::Focus => {
                    self.focus_editor();
                    return true;
                }
                AccessAction::SetTextSelection => {
                    if self.painted_revision != Some(self.layout_revision) {
                        return false;
                    }
                    let Some(ActionData::SetTextSelection(selection)) = data else {
                        return false;
                    };
                    let buffer = self.buffer.as_mut().unwrap();
                    // A live composition owns its provisional range; settle it
                    // through normal input before accepting a different range.
                    if buffer.editor.is_composing() {
                        return false;
                    }
                    let Some((anchor, focus)) = self.text_access.borrow().selection_bytes(
                        self.layout_revision,
                        &buffer.editor.laid_blocks(),
                        selection,
                    ) else {
                        return false;
                    };
                    let selected = buffer
                        .editor
                        .select_byte_range(&mut self.engine, anchor, focus);
                    return selected;
                }
                _ => return false,
            }
        }
        if target == cx.occurrence("menu") && action == AccessAction::Click {
            self.requests.push(super::NotepadRequest::OpenMenu);
            return true;
        }
        false
    }
}
