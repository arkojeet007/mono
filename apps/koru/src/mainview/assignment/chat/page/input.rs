// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_workspace_host::{ImeTarget, ImeTargetId};
use winit::{
    event::{Ime, MouseScrollDelta},
    keyboard::{Key as Input, ModifiersState, NamedKey},
    window::CursorIcon,
};

#[derive(Clone, Copy)]
enum Hit {
    Bubble,
    Header,
    Chat(f32, f32),
}
impl MainView {
    pub(crate) fn page_visit(&self) -> Option<Uuid> {
        self.page_owner_current()
            .then_some(self.assignment_slot.page.visit.as_ref()?.opening)
    }
    pub(crate) fn page_surface(&self) -> Option<&ChatSurface> {
        self.page_visit()?;
        Some(self.assignment_slot.page.live()?.surface())
    }
    pub(crate) fn page_surface_mut(&mut self) -> Option<&mut ChatSurface> {
        self.page_visit()?;
        Some(self.assignment_slot.page.live_mut()?.surface_mut())
    }
    pub(crate) fn page_live(&self) -> bool {
        self.page_surface().is_some()
    }
    pub(super) fn page_visible(&self) -> bool {
        self.page_owner_current()
            // A room picked in Chats resolves into a tab. Don't flash the
            // page panel while the workspace checks who can still reply.
            && !self.assignment_slot.current.as_ref().is_some_and(|p| p.workspace_owned && p.job.is_some())
            && (self.assignment_slot.open() || self.assignment_slot.page.bubble.is_some())
    }
    pub(super) fn page_chat_focused(&self) -> bool {
        self.assignment_slot.page.focus == Some(Focus::Chat)
            && !self.assignment_slot.covers_chat()
            && self
                .assignment_slot
                .current
                .as_ref()
                .is_some_and(|p| p.header.focus.is_none())
    }
    pub(crate) fn page_visible_reply(&self) -> Option<(ChatId, u64)> {
        let p = &self.assignment_slot.page;
        if self.assignment_slot.covers_chat() || p.live()?.showing_card() {
            return None;
        }
        p.bounds?.chat?;
        let thread = p.visit.as_ref()?.thread;
        Some((thread, self.page_surface()?.visible_reply_position(thread)?))
    }
    pub(crate) fn page_bubble_visible(&self) -> bool {
        self.assignment_slot.page.bubble.is_some() && self.page_owner_current()
    }
    pub(crate) fn page_has_focus(&self) -> bool {
        self.assignment_slot.page.focus.is_some() && self.page_owner_current() && !self.ai_focused
    }
    pub(crate) fn blur_page(&mut self) {
        self.assignment_slot.page.focus = None;
    }
    pub(super) fn focus_page(&mut self, target: Focus) {
        self.chrome_focus = None;
        self.ai_focused = false;
        self.clear_artifact_half_focus();
        self.explore.clear_focus();
        self.assignment_slot.page.focus = Some(target);
    }
    pub(crate) fn focus_page_bubble(&mut self) -> bool {
        if !self.page_bubble_visible() {
            return false;
        }
        self.focus_page(Focus::Bubble);
        true
    }
    pub(crate) fn page_dictation_target(&self) -> Option<Uuid> {
        let p = &self.assignment_slot.page;
        if !self.page_has_focus()
            || self.blockers().is_blocking()
            || !self.page_chat_focused()
            || p.live()?.showing_card()
            || p.live()?.focused_id().is_some()
        {
            return None;
        }
        self.page_visit()
    }
    pub(crate) fn page_composer_point(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let p = &self.assignment_slot.page;
        let r = p.bounds?.chat?;
        let b = p.live()?.body()?;
        Some((x - r.x - b.x, y - r.y - b.y))
    }
    pub(crate) fn page_ime_target(&self) -> Option<ImeTarget> {
        self.page_dictation_target()?;
        let mut target = self.assignment_slot.page.live()?.ime_target()?;
        let r = self.assignment_slot.page.bounds?.chat?;
        if let Some(rect) = target.cursor_area.as_mut() {
            rect.x += r.x;
            rect.y += r.y;
        }
        Some(target)
    }
    pub(crate) fn page_ime(&mut self, ws: &mut WorkspaceDoc, id: ImeTargetId, event: &Ime) -> bool {
        self.page_ime_target().is_some_and(|t| t.id == id)
            && self
                .assignment_slot
                .page
                .live_mut()
                .is_some_and(|v| v.ime(ws, id, event))
    }
    pub(crate) fn page_key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &Input,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        if !self.page_has_focus() || self.blockers().is_blocking() {
            return None;
        }
        match self.assignment_slot.page.focus? {
            Focus::Bubble => {
                if matches!(key, Input::Named(NamedKey::F6)) {
                    return None;
                }
                if mods.is_empty() && matches!(key, Input::Named(NamedKey::Enter | NamedKey::Space))
                {
                    return Some(if self.assignment_slot.open() {
                        self.focus_page(Focus::Chat);
                        true
                    } else {
                        self.start_page_chat()
                    });
                }
                self.blur_page();
                if matches!(key, Input::Named(NamedKey::Escape)) {
                    return Some(true);
                }
                return None;
            }
            Focus::Chat => {}
        }
        use crate::mainview::keys::{self, Chord};
        match keys::resolve(key, text, mods) {
            Some(Chord::FocusChrome | Chord::FocusChromeBack) | None => {}
            Some(Chord::AssignToBot) => return Some(true),
            Some(_) => {
                self.blur_page();
                return None;
            }
        }
        if !self.page_chat_focused()
            || (matches!(key, Input::Named(NamedKey::Tab))
                && mods == ModifiersState::SHIFT
                && self
                    .assignment_slot
                    .page
                    .live()
                    .is_none_or(|v| v.focused_id().is_none()))
        {
            if matches!(key, Input::Named(NamedKey::Enter))
                && self
                    .assignment_slot
                    .current
                    .as_ref()
                    .is_some_and(|p| p.error.is_some() && p.header.focus.is_none())
            {
                return Some(self.run_assignment_control(super::super::header::Control::Retry));
            }
            return Some(self.page_controls_key(key, text, mods));
        }
        if let Some(view) = self.assignment_slot.page.live_mut() {
            let handled = view.key(ws, key, text, mods);
            return Some(self.page_requests() | self.serve_chat_microphones() | handled);
        }
        Some(true)
    }
    fn page_hit(&self, x: f32, y: f32) -> Option<Hit> {
        let p = &self.assignment_slot.page;
        let layout = p.bounds?;
        if !self.page_visible() || self.blockers().is_blocking() || self.profile_wait_visible() {
            return None;
        }
        if !self.assignment_slot.covers_chat()
            && let Some(r) = layout.chat
            && r.contains(x, y)
        {
            return Some(Hit::Chat(x - r.x, y - r.y));
        }
        if self.assignment_slot.open() && p.panel.is_some_and(|r| r.contains(x, y)) {
            return Some(Hit::Header);
        }
        (p.bubble.is_some() && layout.bubble.contains(x, y)).then_some(Hit::Bubble)
    }
    pub(crate) fn page_press(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        match self.page_hit(x, y) {
            Some(Hit::Bubble) => {
                if !self.finish_page_chat(false, true) {
                    self.start_page_chat();
                }
            }
            Some(Hit::Header) => {
                self.focus_page(Focus::Chat);
                self.page_controls_press(x, y);
            }
            Some(Hit::Chat(x, y)) => {
                if let Some(p) = self.assignment_slot.current.as_mut() {
                    p.header.focus = None;
                }
                self.focus_page(Focus::Chat);
                self.assignment_slot.page.pressed = true;
                if let Some(view) = self.assignment_slot.page.live_mut() {
                    view.mouse_down(ws, x, y, ctrl);
                    self.page_requests();
                    self.serve_chat_microphones();
                }
            }
            None => {
                if !self.blockers().is_blocking() {
                    self.blur_page();
                }
                return false;
            }
        }
        true
    }
    pub(crate) fn page_motion(&mut self, x: f32, y: f32) -> Option<bool> {
        if !self.page_visible() || self.blockers().is_blocking() || self.profile_wait_visible() {
            return None;
        }
        let hit = self.page_hit(x, y);
        let header = self.assignment_slot.open() && self.page_controls_hover(x, y);
        let covered = self.assignment_slot.covers_chat();
        let p = &mut self.assignment_slot.page;
        let hovered = matches!(hit, Some(Hit::Bubble));
        let mut changed = header || hovered != p.hover;
        p.hover = hovered;
        if !covered
            && let Some(r) = p.bounds.and_then(|b| b.chat)
            && let Some(view) = p.live_mut()
        {
            changed |= view.mouse_move(x - r.x, y - r.y);
        }
        (hit.is_some() || p.pressed || changed).then_some(changed)
    }
    pub(crate) fn page_release(&mut self, ws: &mut WorkspaceDoc) -> bool {
        if !std::mem::take(&mut self.assignment_slot.page.pressed) {
            return false;
        }
        if !self.blockers().is_blocking()
            && self.page_owner_current()
            && let Some(v) = self.assignment_slot.page.live_mut()
        {
            v.mouse_up(ws);
            self.page_requests();
        }
        true
    }
    pub(crate) fn page_double_click(&mut self, ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        let Some(hit) = self.page_hit(x, y) else {
            return false;
        };
        if let Hit::Chat(x, y) = hit
            && let Some(v) = self.assignment_slot.page.live_mut()
        {
            v.mouse_double_click(ws, x, y);
        }
        true
    }
    pub(crate) fn page_context(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32) -> bool {
        let Some(hit) = self.page_hit(x, y) else {
            return false;
        };
        if let Hit::Chat(x, y) = hit {
            self.focus_page(Focus::Chat);
            if let Some(v) = self.assignment_slot.page.live_mut() {
                v.context_menu(ws, x, y);
            }
        }
        true
    }
    pub(crate) fn page_scroll(&mut self, d: MouseScrollDelta) -> bool {
        let Some(hit) = self.page_hit(self.pointer.0, self.pointer.1) else {
            return false;
        };
        if let Hit::Header = hit {
            self.artifact_scroll(false, -Self::wheel_lines(d) * 32.);
        }
        if let Hit::Chat(..) = hit
            && let Some(v) = self.assignment_slot.page.live_mut()
        {
            v.scroll_by(d);
        }
        true
    }
    pub(crate) fn page_cursor(&self) -> Option<CursorIcon> {
        Some(match self.page_hit(self.pointer.0, self.pointer.1)? {
            Hit::Header | Hit::Bubble => CursorIcon::Pointer,
            Hit::Chat(..) => self
                .assignment_slot
                .page
                .live()
                .map_or(CursorIcon::Default, View::cursor_icon),
        })
    }
}
