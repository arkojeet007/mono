// SPDX-License-Identifier: MPL-2.0

//! **The Launcher for a screen reader**: the page of a New Tab as a region of
//! the window, and the panel over the window as a dialog.
//!
//! The surface says what is on it, read from the frame it drew, and where the
//! keyboard is ([`SearchSurface::spoken`]). What is added here is where it
//! stands in the window and its ids. A request names one of those ids, so it
//! is answered only while what it names is on the surface.

use accesskit::{Action, Role};
use koru_draw::el::{self, SemNode};
use koru_draw::geometry::Rect;
use koru_workspace_host::accessibility::{ControlPart, Occurrence, Revision, SemanticNode};

use super::{SHELL, Shell};
use crate::mainview::MainView;
use crate::mainview::tab::TabView;
use crate::search::SearchSurface;

const LAUNCHER: &str = "launcher";
const PAGE: ControlPart = ControlPart::new("page");

impl MainView {
    /// The New Tab in front, when it is what the keyboard is on.
    pub(super) fn new_tab_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let (surface, area) = self.new_tab_spoken()?;
        Some(
            SemanticNode::new(cx.surface(LAUNCHER, PAGE), Role::Region)
                .with_label(self.tabs().active_tab().label.clone())
                .with_bounds(area)
                .with_children(project(cx, surface, area)),
        )
    }

    pub(super) fn new_tab_focus(&self, cx: &Shell) -> Option<Occurrence> {
        let (surface, _) = self.new_tab_spoken()?;
        Some(occurrence(cx, surface.spoken().1))
    }

    fn new_tab_spoken(&self) -> Option<(&SearchSurface, Rect)> {
        match &self.tabs().active_tab().view {
            TabView::NewTab(page) => Some((page.surface()?, self.focused_view_rect())),
            _ => None,
        }
    }

    /// The panel over the window, by the name its part gives every prompt.
    pub(super) fn search_panel_semantics(
        &self,
        cx: &Shell,
        part: ControlPart,
    ) -> Option<SemanticNode> {
        let area = self.search_bounds();
        let children = project(cx, self.search.as_ref()?, area);
        Some(
            SemanticNode::new(cx.surface(SHELL, part), Role::Dialog)
                .with_label(koru_i18n::t(cx.lang, koru_i18n::Key::LchName))
                .with_bounds(area)
                .modal()
                .with_children(children),
        )
    }

    pub(super) fn search_panel_focus(&self, cx: &Shell) -> Option<Occurrence> {
        Some(occurrence(cx, self.search.as_ref()?.spoken().1))
    }

    pub(super) fn revise_launcher(&self, rev: &mut Revision) {
        let spoken = self
            .search
            .as_ref()
            .or_else(|| self.new_tab_spoken().map(|(surface, _)| surface));
        match spoken {
            Some(surface) => {
                let (_, focus) = surface.spoken();
                rev.byte(1).u64(surface.spoken_revision());
                if let el::Object::Model(id) = focus.object {
                    rev.u64(id as u64).u64((id >> 64) as u64);
                }
                rev.str(focus.part);
            }
            None => {
                rev.byte(0);
            }
        }
    }

    /// Whether a request names something on the panel.
    pub(super) fn launcher_is_target(&self, target: Occurrence) -> bool {
        self.search
            .as_ref()
            .is_some_and(|surface| named(surface, target).is_some())
    }

    /// A request to the panel, or to the page when there is no panel.
    pub(super) fn launcher_action(&mut self, target: Occurrence, action: Action) -> bool {
        let surface = match (
            self.search.is_some(),
            &mut self.panes.focused_mut().active_mut().view,
        ) {
            (true, _) => self.search.as_mut(),
            (false, TabView::NewTab(page)) => page.surface_mut(),
            _ => None,
        };
        let Some(surface) = surface else {
            return false;
        };
        let Some(key) = named(surface, target) else {
            return false;
        };
        match action {
            Action::Focus => surface.focus_semantic(key),
            Action::Click => {
                let pressed = surface.press_semantic(key);
                self.service_launchers();
                pressed
            }
            _ => false,
        }
    }
}

/// The surface's nodes where they are in the window.
fn project(cx: &Shell, surface: &SearchSurface, area: Rect) -> Vec<SemanticNode> {
    surface
        .spoken()
        .0
        .iter()
        .map(|node| project_node(cx, node, area))
        .collect()
}

fn project_node(cx: &Shell, node: &SemNode, area: Rect) -> SemanticNode {
    let role = match node.role {
        el::Role::Menu => Role::Menu,
        el::Role::MenuItem => Role::MenuItem,
        el::Role::Heading => Role::Heading,
        el::Role::Button => Role::Button,
        el::Role::Group => Role::Group,
        el::Role::List => Role::List,
        el::Role::ListItem => Role::ListItem,
        el::Role::Image => Role::Image,
        el::Role::TextInput => Role::SearchInput,
    };
    let id = node
        .key
        .map_or_else(|| cx.surface(LAUNCHER, PAGE), |key| occurrence(cx, key));
    let mut out = SemanticNode::new(id, role).with_bounds(Rect::new(
        area.x + node.bounds.x,
        area.y + node.bounds.y,
        node.bounds.w,
        node.bounds.h,
    ));
    match &node.name {
        Some(el::Name::Key(key)) => out = out.with_label(koru_i18n::t(cx.lang, *key)),
        Some(el::Name::Text(words)) => out = out.with_label(words.clone()),
        None => {}
    }
    if let Some(selected) = node.selected {
        out = out.with_selected(selected);
    }
    out.disabled = node.disabled;
    out.with_actions(node.actions.iter().map(|action| match action {
        el::Action::Click => Action::Click,
        el::Action::Focus => Action::Focus,
    }))
    .with_children(
        node.children
            .iter()
            .map(|child| project_node(cx, child, area))
            .collect(),
    )
}

fn occurrence(cx: &Shell, key: el::Key) -> Occurrence {
    let part = ControlPart::new(key.part);
    match key.object {
        el::Object::Model(id) => {
            Occurrence::model(cx.window, cx.view, uuid::Uuid::from_u128(id), part)
        }
        el::Object::Surface(_) => cx.surface(LAUNCHER, part),
    }
}

/// The key on the surface a request names.
fn named(surface: &SearchSurface, target: Occurrence) -> Option<el::Key> {
    fn find(nodes: &[SemNode], target: Occurrence) -> Option<el::Key> {
        nodes.iter().find_map(|node| {
            node.key
                .filter(|key| is_named(*key, target))
                .or_else(|| find(&node.children, target))
        })
    }
    find(&surface.spoken().0, target)
}

fn is_named(key: el::Key, target: Occurrence) -> bool {
    use koru_workspace_host::accessibility::ObjectKey;
    if target.part != ControlPart::new(key.part) {
        return false;
    }
    match (key.object, target.object) {
        (el::Object::Model(id), ObjectKey::Model(named)) => uuid::Uuid::from_u128(id) == named,
        (el::Object::Surface(_), ObjectKey::Surface(named)) => named == LAUNCHER,
        _ => false,
    }
}
