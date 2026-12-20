// SPDX-License-Identifier: MPL-2.0

//! A New Tab: the Launcher as the page of a tab.
//!
//! It lives for the session and is never written to it. What is opened from it
//! takes its place in the strip (`TabElement::gives_way`), so choosing
//! something costs no tab.

use koru_core::schema::WorkspaceDoc;
use koru_core::{ProfileId, WorkspaceId};
use koru_search_ui::LauncherFrame;
use koru_workspace_host::View;

use crate::search::SearchSurface;

/// Where a New Tab looks: the workspace the window is on, or nowhere in
/// particular while it is on none.
pub(crate) type Place = Option<(ProfileId, WorkspaceId, String)>;

/// **The page waits for its window.** A tab is made before anybody knows which
/// workspace it is for, so the surface is built when the window says, and not
/// before: one built early would ask for the wrong workspace's things.
#[derive(Default)]
pub struct NewTabView {
    surface: Option<SearchSurface>,
    bound: Place,
    size: (f32, f32),
}

impl NewTabView {
    /// The window is on `place`. Returns whether anything changed.
    pub(crate) fn bind(&mut self, place: &Place) -> bool {
        if let Some(surface) = &mut self.surface {
            if self.bound == *place {
                return false;
            }
            match place.clone() {
                Some((profile, workspace, name)) if self.bound.is_some() => {
                    surface.resume_in_workspace(profile, workspace, name);
                }
                _ => self.surface = Some(Self::build(place, self.size)),
            }
        } else {
            self.surface = Some(Self::build(place, self.size));
        }
        self.bound = place.clone();
        true
    }

    fn build(place: &Place, size: (f32, f32)) -> SearchSurface {
        let mut surface = match place.clone() {
            Some((profile, workspace, name)) => {
                SearchSurface::for_workspace(profile, workspace, name)
            }
            None => SearchSurface::new(),
        };
        if size.0 > 0.0 {
            surface.set_viewport(size.0, size.1);
        }
        surface.host_in_app(LauncherFrame::NewTab);
        surface
    }

    pub(crate) fn surface(&self) -> Option<&SearchSurface> {
        self.surface.as_ref()
    }

    pub(crate) fn surface_mut(&mut self) -> Option<&mut SearchSurface> {
        self.surface.as_mut()
    }

    /// Whether something is typed in it. The strip's icon says which of its
    /// two faces the page has.
    pub(crate) fn searching(&self) -> bool {
        self.surface
            .as_ref()
            .is_some_and(|surface| !surface.query_is_empty())
    }
}

impl View for NewTabView {
    fn key(
        &mut self,
        ws: &mut WorkspaceDoc,
        key: &winit::keyboard::Key,
        text: Option<&str>,
        mods: winit::keyboard::ModifiersState,
    ) -> bool {
        self.surface
            .as_mut()
            .is_some_and(|surface| surface.key(ws, key, text, mods))
    }

    fn mouse_down(&mut self, ws: &mut WorkspaceDoc, x: f32, y: f32, ctrl: bool) -> bool {
        self.surface
            .as_mut()
            .is_some_and(|surface| surface.mouse_down(ws, x, y, ctrl))
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.surface
            .as_mut()
            .is_some_and(|surface| surface.mouse_move(x, y))
    }

    fn mouse_up(&mut self, ws: &mut WorkspaceDoc) -> bool {
        self.surface
            .as_mut()
            .is_some_and(|surface| surface.mouse_up(ws))
    }

    fn mouse_double_click(&mut self, ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        self.surface
            .as_mut()
            .is_some_and(|surface| surface.mouse_double_click(ws, x, y))
    }

    fn scroll_by(&mut self, delta: winit::event::MouseScrollDelta) {
        if let Some(surface) = &mut self.surface {
            surface.scroll_by(delta);
        }
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.size = (w, h);
        if let Some(surface) = &mut self.surface {
            surface.set_viewport(w, h);
        }
    }

    fn cursor_icon(&self) -> winit::window::CursorIcon {
        self.surface
            .as_ref()
            .map_or_else(Default::default, View::cursor_icon)
    }

    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn reseat(&mut self, _ws: &WorkspaceDoc) {}

    fn invalidate(&mut self) {
        if let Some(surface) = &mut self.surface {
            surface.invalidate();
        }
    }

    fn maintenance_deadline(&self) -> Option<std::time::Instant> {
        self.surface.as_ref()?.maintenance_deadline()
    }

    fn maintain(&mut self, ws: &mut WorkspaceDoc, now: std::time::Instant) -> bool {
        self.surface
            .as_mut()
            .is_some_and(|surface| surface.maintain(ws, now))
    }

    fn animating(&self) -> bool {
        self.surface.as_ref().is_some_and(View::animating)
    }

    fn draw(
        &mut self,
        scene: &mut vello::Scene,
        workspace: &koru_workspace::Workspace,
        images: &koru_draw::ImageCache,
        root: vello::kurbo::Affine,
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        if let Some(surface) = &mut self.surface {
            surface.draw(scene, workspace, images, root, caret_on, pointer);
        }
    }
}
