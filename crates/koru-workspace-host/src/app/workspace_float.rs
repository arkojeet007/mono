// SPDX-License-Identifier: MPL-2.0
//! The workspace icon is passive. Only its companion is ever a key window.

use super::*;
use crate::{FloatCommand, ItemAction};

const PANEL_GAP: f64 = 12.;

// Only a passive icon and its surface host share this link. Resolve the
// actual bounds on right-click, so a dragged chat never needs position polling.
#[derive(Clone, Default)]
pub(crate) struct BubbleMenu(Arc<std::sync::Mutex<Companion>>);

#[derive(Default)]
struct Companion {
    window: std::sync::Weak<Window>,
    size: Option<(f32, f32)>,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuEdge {
    Above { align_right: bool },
    Below { align_right: bool },
    Left,
    Right,
}

#[cfg(any(windows, test))]
fn menu_edge(
    (x, y, w, h): (i32, i32, i32, i32),
    (px, py, pw, ph): (i32, i32, i32, i32),
) -> MenuEdge {
    // For an above/below chat, grow into the same horizontal half as
    // the conversation. A side placement takes priority once disjoint.
    let align_right = px + pw / 2 <= x + w / 2;
    if px + pw <= x {
        MenuEdge::Left
    } else if px >= x + w {
        MenuEdge::Right
    } else if py + ph <= y {
        MenuEdge::Above { align_right }
    } else if py >= y + h {
        MenuEdge::Below { align_right }
    } else if align_right {
        MenuEdge::Left
    } else {
        MenuEdge::Right
    }
}

#[cfg(windows)]
impl BubbleMenu {
    pub(crate) fn anchor(&self, icon: &Window) -> Option<(MenuEdge, i32)> {
        let monitor = icon.current_monitor()?;
        let area = work_area(&monitor);
        let scale = monitor.scale_factor();
        let gap = (PANEL_GAP * scale) as i32;
        let rect = physical(icon)?;
        let (live, saved) = {
            let chat = self.0.lock().ok()?;
            (chat.window.upgrade(), chat.size)
        };
        let panel = live
            .filter(|w| {
                w.is_visible() == Some(true) && w.current_monitor().as_ref() == Some(&monitor)
            })
            .and_then(|w| physical(&w))
            .unwrap_or_else(|| {
                let (default, min) = crate::FLOATING_CHAT_SIZE;
                let size = companion_size(saved.unwrap_or(default), min, area, scale);
                let (x, y) = beside(area, rect, size, gap);
                (x, y, size.0, size.1)
            });
        Some((menu_edge(rect, panel), gap))
    }
}

#[derive(Clone, Copy)]
pub(super) struct CompanionDrag {
    panel: WindowId,
    icon: WindowId,
    owner: FloatingWindow,
    start: (i32, i32),
    offset: (i32, i32),
}

impl CompanionDrag {
    pub(super) fn includes(self, id: WindowId) -> bool {
        id == self.panel || id == self.icon
    }

    fn translate(self, x: i32, y: i32) -> (i32, i32) {
        (x + self.offset.0, y + self.offset.1)
    }
}

#[derive(Clone, Copy)]
pub(super) struct BubbleDrag {
    pub(super) icon: WindowId,
    owner: FloatingWindow,
    hidden: Option<WindowId>,
}

impl BubbleDrag {
    pub(super) fn defers_position(self, id: WindowId) -> bool {
        self.icon == id && matches!(self.owner, FloatingWindow::Item { .. })
    }

    fn resumes(self, icon: WindowId, owner: FloatingWindow, panel: WindowId) -> bool {
        self.icon == icon && self.owner == owner && self.hidden == Some(panel)
    }
}

fn owns_companion(owner: FloatingWindow, compact: bool, item: Option<FloatingWindow>) -> bool {
    compact
        && match owner {
            FloatingWindow::Workspace(_) => item.is_none(),
            FloatingWindow::Item { .. } => item == Some(owner),
            FloatingWindow::Support => false,
        }
}

/// The first free slot in the corner stack, then the next column.
fn vacant(
    (x, y): (i32, i32),
    (w, h): (i32, i32),
    (l, t, _, _): (i32, i32, i32, i32),
    occupied: &[(i32, i32, i32, i32)],
) -> (i32, i32) {
    let mut a = x;
    while a >= l {
        let mut b = y;
        while b >= t {
            if occupied
                .iter()
                .all(|&(xx, yy, ww, hh)| a + w <= xx || xx + ww <= a || b + h <= yy || yy + hh <= b)
            {
                return (a, b);
            }
            b -= h.max(1);
        }
        a -= w.max(1);
    }
    (x, y)
}

fn docked_by_drop(
    (x, y, w, h): (i32, i32, i32, i32),
    (a, b, width, height): (i32, i32, i32, i32),
) -> bool {
    let (cx, cy) = (x + w / 2, y + h / 2);
    (a..a + width).contains(&cx) && (b..b + height).contains(&cy)
}
fn physical(window: &Window) -> Option<(i32, i32, i32, i32)> {
    let p = window.outer_position().ok()?;
    let size = window.outer_size();
    Some((p.x, p.y, size.width as i32, size.height as i32))
}

fn bounds(monitor: &MonitorHandle) -> (i32, i32, i32, i32) {
    let origin = monitor.position();
    let size = monitor.size();
    (
        origin.x,
        origin.y,
        origin.x.saturating_add(size.width as i32),
        origin.y.saturating_add(size.height as i32),
    )
}

fn work_area(monitor: &MonitorHandle) -> (i32, i32, i32, i32) {
    #[cfg(windows)]
    if let Some(area) = snap::work_area(monitor) {
        return area;
    }
    bounds(monitor)
}

fn fit_position(
    (l, t, r, b): (i32, i32, i32, i32),
    (x, y): (i32, i32),
    (width, height): (i32, i32),
) -> (i32, i32) {
    (
        x.clamp(l, (r - width).max(l)),
        y.clamp(t, (b - height).max(t)),
    )
}

fn beside(
    (l, t, r, b): (i32, i32, i32, i32),
    (x, y, w, h): (i32, i32, i32, i32),
    (width, height): (i32, i32),
    gap: i32,
) -> (i32, i32) {
    let above = y - height - gap;
    let below = y + h + gap;
    let left = x - width - gap;
    let right = x + w + gap;
    let (x, y) = if above >= t {
        (x + w - width, above)
    } else if below + height <= b {
        (x + w - width, below)
    } else if left >= l {
        (left, y - height / 2)
    } else {
        (right, y - height / 2)
    };
    fit_position((l, t, r, b), (x, y), (width, height))
}

// Keep the bubble on the same edge when possible. Near a work-area edge
// choose the closest available side, allowing a smaller gap on tight screens.
fn bubble_beside_chat(
    area @ (l, t, r, b): (i32, i32, i32, i32),
    (x, y, w, h): (i32, i32, i32, i32),
    size @ (iw, ih): (i32, i32),
    preferred: (i32, i32),
    gap: i32,
) -> (i32, i32) {
    let aligned = x + w - iw;
    let middle = y + h / 2;
    for space in [gap, 0] {
        let candidates = [
            (aligned, y + h + space),
            (aligned, y - ih - space),
            (x + w + space, middle),
            (x - iw - space, middle),
        ];
        if let Some(at) = candidates
            .into_iter()
            .filter(|&(a, btm)| a >= l && a + iw <= r && btm >= t && btm + ih <= b)
            .min_by_key(|&(a, b)| a.abs_diff(preferred.0) + b.abs_diff(preferred.1))
        {
            return at;
        }
    }
    fit_position(area, (aligned, y + h + gap), size)
}

fn companion_size(
    preferred: (f32, f32),
    min: (f32, f32),
    (l, t, r, b): (i32, i32, i32, i32),
    scale: f64,
) -> (i32, i32) {
    let fit = |value: f32, floor: f32, extent: i32| {
        let px = |v: f32| (f64::from(v) * scale).round() as i32;
        px(value.max(floor)).min(extent.max(1))
    };
    (
        fit(preferred.0, min.0, r - l),
        fit(preferred.1, min.1, b - t),
    )
}

impl<H: Host> App<H> {
    // The avatar toggles a visible chat even after another window takes focus.
    // A covered chat still owns its live Inbox, scroll position and drafts.
    fn chat_visible(&self, panel: Option<WindowId>) -> bool {
        panel.and_then(|id| self.panes.get(&id)).is_some_and(|p| {
            !p.stowed
                && !p.occluded
                && p.window.is_visible() == Some(true)
                && p.window.is_minimized() != Some(true)
        })
    }

    pub(super) fn begin_companion_drag(&mut self, panel: WindowId) {
        let chat = &self.panes[&panel];
        let owner = chat
            .view
            .companion_item()
            .unwrap_or(FloatingWindow::Workspace(self.runtime.current));
        let Some((&icon, bubble)) = self.panes.iter().find(|(_, p)| {
            p.floating_place == Some(owner) && !p.stowed && p.view.visible_after_restore()
        }) else {
            return;
        };
        let (Ok(at), Ok(face)) = (chat.window.outer_position(), bubble.window.outer_position())
        else {
            return;
        };
        self.companion_drag = Some(CompanionDrag {
            panel,
            icon,
            owner,
            start: (at.x, at.y),
            offset: (face.x - at.x, face.y - at.y),
        });
    }

    // No work-area queries, layout or position feedback from moving the icon.
    pub(super) fn follow_companion(&self, id: WindowId, at: winit::dpi::PhysicalPosition<i32>) {
        if let Some(drag) = self.companion_drag
            && id == drag.panel
            && let Some(icon) = self.panes.get(&drag.icon)
            && icon.floating_place == Some(drag.owner)
        {
            let (x, y) = drag.translate(at.x, at.y);
            icon.window
                .set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        }
    }

    fn finish_companion_drag(&mut self) {
        if !press_ended_unseen(self.companion_drag.is_some()) {
            return;
        }
        let Some(drag) = self.companion_drag.take() else {
            return;
        };
        let (Some(chat), Some(icon)) = (self.panes.get(&drag.panel), self.panes.get(&drag.icon))
        else {
            return;
        };
        if icon.floating_place != Some(drag.owner)
            || icon.stowed
            || chat.stowed
            || !owns_companion(
                drag.owner,
                chat.view.floating_companion(),
                chat.view.companion_item(),
            )
            || chat.window.is_maximized()
            || chat.window.is_minimized() == Some(true)
        {
            return;
        }
        self.fit_moved_companion(drag.panel);
        let (Some(monitor), Some(rect), Some((size, _))) = (
            chat.window.current_monitor(),
            physical(&chat.window),
            icon.view.preferred_window_size(),
        ) else {
            return;
        };
        if (rect.0, rect.1) == drag.start {
            return;
        }
        let scale = monitor.scale_factor();
        let px = |n: f32| (f64::from(n) * scale).round() as i32;
        let (x, y) = bubble_beside_chat(
            work_area(&monitor),
            rect,
            (px(size.0), px(size.1)),
            drag.translate(rect.0, rect.1),
            (PANEL_GAP * scale) as i32,
        );
        icon.window
            .set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
    }

    /// Keep a manually moved chat on the destination display. Do this after
    /// native dragging settles, never in the per-pixel move path.
    pub(super) fn fit_moved_companion(&self, id: WindowId) {
        let Some(pane) = self.panes.get(&id).filter(|p| p.view.floating_companion()) else {
            return;
        };
        let window = &pane.window;
        if window.is_maximized()
            || window.is_minimized() == Some(true)
            || !press_ended_unseen(true)
            || self.companion_resize.is_some_and(|(panel, _)| panel == id)
        {
            return;
        }
        let (Some(monitor), Some((x, y, w, h))) = (window.current_monitor(), physical(window))
        else {
            return;
        };
        let area = work_area(&monitor);
        let scale = monitor.scale_factor();
        let current = ((w as f64 / scale) as f32, (h as f64 / scale) as f32);
        let min = pane_min_logical_size(&pane.view);
        let fitted = companion_size(current, min, area, scale);
        if fitted != (w, h) {
            let (mw, mh) = companion_size(min, min, area, scale);
            window.set_min_inner_size(Some(winit::dpi::PhysicalSize::new(mw as u32, mh as u32)));
            let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(
                fitted.0 as u32,
                fitted.1 as u32,
            ));
        }
        let at = fit_position(area, (x, y), fitted);
        if at != (x, y) {
            window.set_outer_position(winit::dpi::PhysicalPosition::new(at.0, at.1));
        }
    }

    // Only an intentional edge resize changes the preference. Initial layout,
    // moving between displays and temporarily fitting a smaller work area do not.
    fn finish_companion_resize(&mut self) {
        if !press_ended_unseen(self.companion_resize.is_some()) {
            return;
        }
        let Some((id, start)) = self.companion_resize.take() else {
            return;
        };
        let Some(pane) = self.panes.get(&id) else {
            return;
        };
        let size = pane.window.inner_size();
        if size == start || pane.window.is_maximized() || pane.window.is_minimized() == Some(true) {
            return;
        }
        let size = size.to_logical::<f32>(pane.window.scale_factor());
        if crate::settings::usable_window_size(
            size.width,
            size.height,
            pane_min_logical_size(&pane.view),
        ) {
            let owner = pane
                .view
                .companion_item()
                .unwrap_or(FloatingWindow::Workspace(self.runtime.current));
            self.runtime
                .settings
                .floating_sizes
                .insert(owner, (size.width, size.height));
        }
        self.fit_moved_companion(id);
    }

    pub(super) fn float_corner(
        &self,
        event_loop: &ActiveEventLoop,
        which: FloatingWindow,
        window_size: (f32, f32),
    ) -> Option<(i32, i32)> {
        let monitors = event_loop
            .available_monitors()
            .map(|monitor| (bounds(&monitor), monitor.scale_factor()));
        let remembered = self
            .runtime
            .settings
            .restore_floating(which, window_size, monitors);
        remembered.or_else(|| {
            let monitor = self
                .primary
                .and_then(|id| self.panes.get(&id))
                .and_then(|pane| pane.window.current_monitor())
                .or_else(|| event_loop.primary_monitor())
                .or_else(|| event_loop.available_monitors().next())?;
            let pos = monitor.position();
            let size = monitor.size();
            let scale = monitor.scale_factor();
            let support = FloatingWindow::Support
                .find_in(
                    self.panes
                        .values()
                        .map(|pane| (pane.view.floating_window(), pane)),
                )
                .filter(|pane| pane.window.is_visible() != Some(false))
                .and_then(|pane| pane.view.preferred_window_size())
                .map(|((_, h), _)| h);
            let corner = which.corner(
                (pos.x, pos.y),
                (size.width, size.height),
                scale,
                window_size,
                support,
            );
            if !matches!(which, FloatingWindow::Item { .. }) {
                return Some(corner);
            }
            let size = (
                (window_size.0 as f64 * scale).round() as i32,
                (window_size.1 as f64 * scale).round() as i32,
            );
            let mut occupied: Vec<_> = self
                .panes
                .values()
                .filter(|p| {
                    p.floating_place.is_some_and(|key| {
                        key != which && key.workspace().is_none_or(|id| id == self.runtime.current)
                    })
                })
                .filter_map(|p| physical(&p.window))
                .collect();
            // Reserve the shared slot even if it has yet to be opened.
            if let FloatingWindow::Item { .. } = which {
                let ws = self.runtime.current;
                let at = FloatingWindow::Workspace(ws).corner(
                    (pos.x, pos.y),
                    (monitor.size().width, monitor.size().height),
                    scale,
                    window_size,
                    support,
                );
                occupied.push((at.0, at.1, size.0, size.1));
            }
            Some(vacant(corner, size, bounds(&monitor), &occupied))
        })
    }

    fn link_bubble_menu(&self, icon: WindowId, companion: Option<WindowId>) {
        let Some(parent) = self.panes.get(&icon) else {
            return;
        };
        let Some(menu) = &parent.bubble_menu else {
            return;
        };
        let panel = companion.and_then(|id| self.panes.get(&id));
        if let Ok(mut link) = menu.0.lock() {
            link.size = parent
                .floating_place
                .and_then(|key| self.runtime.settings.floating_sizes.get(&key).copied());
            link.window = panel.map(|p| Arc::downgrade(&p.window)).unwrap_or_default();
        }
    }

    fn anchor_companion(&self, icon: WindowId, companion: WindowId) {
        let (Some(parent), Some(panel)) = (self.panes.get(&icon), self.panes.get(&companion))
        else {
            return;
        };
        let (Some(monitor), Ok(pos)) = (
            parent.window.current_monitor(),
            parent.window.outer_position(),
        ) else {
            return;
        };
        let size = parent.window.outer_size();
        let scale = monitor.scale_factor();
        let Some((default, min)) = panel.view.preferred_window_size() else {
            return;
        };
        let preferred = parent
            .floating_place
            .and_then(|key| self.runtime.settings.floating_sizes.get(&key).copied())
            .unwrap_or(default);
        let screen = work_area(&monitor);
        let (width, height) = companion_size(preferred, min, screen, scale);
        let (min_w, min_h) = companion_size(min, min, screen, scale);
        panel
            .window
            .set_min_inner_size(Some(winit::dpi::LogicalSize::new(
                min_w as f64 / scale,
                min_h as f64 / scale,
            )));
        let (x, y) = beside(
            screen,
            (pos.x, pos.y, size.width as i32, size.height as i32),
            (width, height),
            (PANEL_GAP * scale) as i32,
        );
        panel
            .window
            .set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        let _ = panel
            .window
            .request_inner_size(winit::dpi::PhysicalSize::new(width as u32, height as u32));
    }

    /// On Windows winit posts the native caption drag. Hide just the open
    /// companion before the move loop runs, keeping its view and draft live.
    pub(super) fn begin_bubble_drag(&mut self, icon: WindowId, owner: FloatingWindow) {
        if owner == FloatingWindow::Support || self.bubble_drag.is_some() {
            return;
        }
        let hidden = self.panes.iter().find_map(|(&id, pane)| {
            (owns_companion(
                owner,
                pane.view.floating_companion(),
                pane.view.companion_item(),
            ) && !pane.stowed
                && pane.view.visible_after_restore()
                && pane.window.is_visible() == Some(true)
                && pane.window.is_minimized() != Some(true))
            .then_some(id)
        });
        if let Some(id) = hidden {
            self.panes[&id].window.set_visible(false);
        }
        self.bubble_drag = Some(BubbleDrag {
            icon,
            owner,
            hidden,
        });
    }

    /// The OS may consume the release. Reconcile only after the move ends,
    /// so passing over the shared icon en route never docks the item.
    fn dropped_item(&mut self, drag: BubbleDrag) -> Option<FloatingWindow> {
        let pane = self.panes.get(&drag.icon)?;
        let item = pane.floating_place?;
        if item.item_in(self.runtime.current).is_none()
            || pane.stowed
            || !pane.view.visible_after_restore()
            || pane.window.is_visible() != Some(true)
        {
            return None;
        }
        let source = physical(&pane.window)?;
        let target = FloatingWindow::Workspace(self.runtime.current)
            .find_in(self.panes.values().map(|p| (p.floating_place, p)))
            .filter(|p| !p.stowed && p.window.is_visible() == Some(true))
            .and_then(|p| physical(&p.window));
        if target.is_some_and(|rect| docked_by_drop(source, rect)) {
            Some(item)
        } else {
            self.runtime
                .settings
                .remember_floating(item, (source.0, source.1));
            None
        }
    }

    // Re-key a live icon and its companion in place. Scope changes must not
    // activate a window or discard a composer. Only the icon itself may
    // demote a profile pin, using its own current authorized snapshot.
    fn sync_item_scopes(&mut self) {
        let current = self.runtime.current;
        let mut changes = Vec::new();
        for p in self.panes.values() {
            if let Some(old @ FloatingWindow::Item { id, workspace }) = p.floating_place
                && let Some((home, profile)) = p.view.floating_item_scope()
                && workspace.is_none() != profile
                && self.runtime.settings.floating_items.contains(&old)
            {
                changes.push((old, id, home, profile));
            }
        }
        // A Bot may become profile-wide while its home icon is parked.
        // Consult only already-visible lists, never start a reader here.
        for &old in &self.runtime.settings.floating_items {
            if let FloatingWindow::Item {
                workspace: Some(home),
                id,
            } = old
                && home != current
                && self
                    .panes
                    .values()
                    .any(|p| p.view.profile_item_home(id) == Some(home))
            {
                changes.push((old, id, home, true));
            }
        }
        if changes.is_empty() {
            return;
        }
        for (old, id, home, profile) in changes {
            for pane in self.panes.values() {
                if pane.view.floating_companion() && pane.view.companion_item() == Some(old) {
                    pane.view.capture(&mut self.runtime.settings);
                }
            }
            let item = self.runtime.settings.pin_item(id, home, profile);
            for pane in self.panes.values_mut() {
                if pane.floating_place == Some(old) {
                    pane.floating_place = Some(item);
                } else if pane.view.companion_item() != Some(old) {
                    continue;
                }
                pane.view.set_profile_item(profile.then_some(home));
            }
        }
        self.sync_pane_context();
    }

    fn sync_items(
        &mut self,
        event_loop: &ActiveEventLoop,
        pending: Option<(WindowId, FloatCommand)>,
        released: Option<BubbleDrag>,
    ) {
        let current = self.runtime.current;
        if self.runtime.live_workspace {
            self.sync_item_scopes();
        }
        let mut command = released
            .and_then(|drag| self.dropped_item(drag))
            .map(|item| (item, ItemAction::Dock));
        if let Some((
            origin,
            FloatCommand::Item {
                workspace,
                id,
                action,
            },
        )) = pending
            && workspace == current
            && self.runtime.live_workspace
            && !id.is_nil()
        {
            let item = if let ItemAction::Pin(_) = action {
                let home = self
                    .panes
                    .get(&origin)
                    .and_then(|p| p.view.profile_item_home(id));
                self.runtime
                    .settings
                    .pin_item(id, home.unwrap_or(workspace), home.is_some())
            } else {
                FloatingWindow::Item {
                    workspace: (!self.runtime.settings.floating_homes.contains_key(&id))
                        .then_some(workspace),
                    id,
                }
            };
            if let ItemAction::Pin(Some((x, y))) = action
                && let Some(p) = self.panes.get(&origin)
                && let Ok(pos) = p.window.inner_position()
            {
                let scale = p.window.scale_factor();
                let offset =
                    |n: i32| ((f64::from(n) * f64::from(self.zoom) - 32.) * scale).round() as i32;
                self.runtime
                    .settings
                    .remember_floating(item, (pos.x + offset(x), pos.y + offset(y)));
            }
            command = Some((item, action));
        }
        if let Some((item, action)) = command {
            let settings = &mut self.runtime.settings;
            match action {
                ItemAction::Dock | ItemAction::Forget => {
                    settings.unpin_item(item, action == ItemAction::Forget);
                }
                _ => {}
            }
            tracing::debug!(
                ?item,
                action = ?std::mem::discriminant(&action),
                count = settings.floating_items.len(),
                "updated floating windows"
            );
        }
        let mut remove = Vec::new();
        let mut icons = std::collections::BTreeMap::new();
        let mut companions = std::collections::BTreeMap::new();
        for (&id, pane) in &self.panes {
            let owner = pane.view.companion_item();
            let Some(which @ FloatingWindow::Item { .. }) = owner.or(pane.floating_place) else {
                continue;
            };
            if !self.runtime.live_workspace
                || !self.runtime.settings.floating_items.contains(&which)
                || (owner.is_some() && command == Some((which, ItemAction::Close)))
            {
                remove.push((id, owner.is_some()));
            } else if which.item_in(current).is_none() {
                if pane.window.is_visible() == Some(true) {
                    pane.window.set_visible(false);
                }
            } else if owner.is_some() {
                companions.insert(which, id);
            } else {
                icons.insert(which, id);
            }
        }
        for (id, companion) in remove {
            if companion {
                self.initiate_close(event_loop, id);
            } else {
                self.close_pane(event_loop, id);
            }
        }
        let Some(profile) =
            self.runtime.profile.id().filter(|_| {
                self.runtime.live_workspace && !self.quitting && !self.panes.is_empty()
            })
        else {
            return;
        };
        let active: Vec<_> = self
            .runtime
            .settings
            .floating_items
            .iter()
            .filter_map(|&item| item.item_in(current).map(|id| (item, id)))
            .collect();
        let mut ids = Vec::with_capacity(active.len());
        for (which, id) in active {
            let home = self.runtime.settings.floating_homes.get(&id).copied();
            let icon = if let Some(&handle) = icons.get(&which) {
                handle
            } else {
                let Some(mut view) = self.host.workspace_float(current, profile, false, Some(id))
                else {
                    continue;
                };
                view.set_profile_item(home);
                let title = self.app_window_title();
                let handle = self.open_pane(event_loop, view, &title);
                self.sync_pane_context();
                handle
            };
            let request = command
                .filter(|(item, _)| *item == which)
                .map(|(_, action)| action);
            let mut panel = companions.get(&which).copied();
            if request == Some(ItemAction::Focus)
                && self
                    .panes
                    .get(&icon)
                    .is_some_and(|p| p.view.visible_after_restore())
            {
                if let Some(peer) = panel {
                    self.foreground_pane(peer);
                } else if let Some(mut view) =
                    self.host.workspace_float(current, profile, true, Some(id))
                {
                    view.set_profile_item(home);
                    let title = self.app_window_title();
                    let peer = self.open_pane(event_loop, view, &title);
                    self.sync_pane_context();
                    self.anchor_companion(icon, peer);
                    self.reveal_pane(peer);
                    self.foreground_pane(peer);
                    panel = Some(peer);
                }
            }
            let reveal = matches!(request, Some(ItemAction::Focus | ItemAction::Pin(_)));
            self.link_bubble_menu(icon, panel);
            let open = self.chat_visible(panel);
            if let Some(p) = self.panes.get_mut(&icon)
                && p.view.sync_workspace_float(true, open, reveal)
            {
                p.window.request_redraw();
            }
            let ready = self
                .panes
                .get(&icon)
                .is_some_and(|p| p.view.visible_after_restore());
            // A hidden admitted item still owns its count. An unverified
            // restored or revoked item must never subtract from the total.
            if self
                .panes
                .get(&icon)
                .is_some_and(|p| p.view.floating_item_scope().is_some())
            {
                ids.push(id);
            }
            if let Some(peer) = panel.and_then(|id| self.panes.get_mut(&id)) {
                peer.view.sync_workspace_float(ready, true, false);
            }
            let visible = ready && self.panes.get(&icon).is_some_and(|p| !p.stowed);
            for handle in [Some(icon), panel].into_iter().flatten() {
                if self
                    .bubble_drag
                    .is_some_and(|drag| drag.hidden == Some(handle))
                {
                    continue;
                }
                if let Some(pane) = self.panes.get(&handle).filter(|p| !p.stowed) {
                    if visible
                        && pane.view.visible_after_restore()
                        && pane.window.is_visible() != Some(true)
                    {
                        if released.is_some_and(|drag| drag.resumes(icon, which, handle)) {
                            self.anchor_companion(icon, handle);
                        }
                        self.reveal_pane(handle);
                    } else if (!visible || !pane.view.visible_after_restore())
                        && pane.window.is_visible() == Some(true)
                    {
                        pane.window.set_visible(false);
                    }
                }
            }
        }
        ids.sort_unstable();
        for pane in self.panes.values_mut() {
            if pane.view.sync_floating_items(&ids) {
                pane.window.request_redraw();
            }
        }
    }

    pub(super) fn sync_workspace_icon(
        &mut self,
        event_loop: &ActiveEventLoop,
        floating_task: bool,
    ) {
        if !koru_window::non_activating::is_supported()
            || self.panes.is_empty()
            || self.quitting
            || self.closing_for_update
        {
            return;
        }
        self.finish_companion_resize();
        self.finish_companion_drag();
        let pending = self
            .panes
            .iter_mut()
            .find_map(|(&id, p)| p.view.take_float_command().map(|cmd| (id, cmd)));
        // A click can arrive before the next occlusion poll. Only reinterpret
        // an avatar toggle, never an explicit close from the panel or Hide.
        let pending = pending.map(|(source, mut cmd)| {
            if matches!(
                cmd,
                FloatCommand::CloseCompanion
                    | FloatCommand::Item {
                        action: ItemAction::Close,
                        ..
                    }
            ) && let Some(icon) = self.panes.get(&source)
                && icon.view.visible_after_restore()
                && let Some(link) = &icon.bubble_menu
                && let Some(window) = link.0.lock().ok().and_then(|c| c.window.upgrade())
                && koru_window::is_window_occluded(&window)
            {
                match &mut cmd {
                    FloatCommand::Item { action, .. } => *action = ItemAction::Focus,
                    _ => cmd = FloatCommand::Focus,
                }
            }
            (source, cmd)
        });
        let command = pending
            .map(|(_, cmd)| cmd)
            .or_else(|| floating_task.then_some(FloatCommand::Focus));
        let released = if press_ended_unseen(self.bubble_drag.is_some()) {
            self.bubble_drag.take()
        } else {
            None
        };
        if released.is_some() {
            self.enforce_bubble_topmost();
        }
        self.sync_items(event_loop, pending, released);
        if self.panes.is_empty() || self.quitting {
            return;
        }
        let workspace = self.runtime.current;
        let mut companion = self.panes.iter().find_map(|(&id, p)| {
            (p.view.floating_companion() && p.view.companion_item().is_none()).then_some(id)
        });
        let icon = self.panes.iter().find_map(|(&id, p)| {
            matches!(p.floating_place, Some(FloatingWindow::Workspace(_))).then_some(id)
        });
        let settings = &mut self.runtime.settings;
        let reveal = matches!(command, Some(FloatCommand::Show | FloatCommand::Focus));
        let enabled =
            self.runtime.live_workspace && settings.choose_workspace_float(workspace, command);
        if !enabled || command == Some(FloatCommand::CloseCompanion) {
            if let Some(id) = companion.take() {
                self.initiate_close(event_loop, id);
            }
            if !enabled {
                if let Some(id) = icon {
                    self.close_pane(event_loop, id);
                }
                for pane in self.panes.values_mut() {
                    if pane.view.companion_item().is_some()
                        || matches!(pane.floating_place, Some(FloatingWindow::Item { .. }))
                    {
                        continue;
                    }
                    if pane.view.sync_workspace_float(false, false, false) {
                        pane.window.request_redraw();
                    }
                }
                return;
            }
        }
        let Some(profile) = self.runtime.profile.id() else {
            return;
        };
        let which = FloatingWindow::Workspace(workspace);
        let id = if let Some(id) = icon {
            if let Some(p) = self
                .panes
                .get(&id)
                .filter(|p| p.floating_place != Some(which))
            {
                let Some((size, _)) = p.view.preferred_window_size() else {
                    return;
                };
                let at = self.float_corner(event_loop, which, size);
                let pane = self.panes.get_mut(&id).unwrap();
                pane.floating_place = Some(which);
                if let Some((x, y)) = at {
                    pane.window
                        .set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
                }
                if let Some(companion) = companion {
                    self.anchor_companion(id, companion);
                }
            }
            id
        } else {
            let Some(view) = self.host.workspace_float(workspace, profile, false, None) else {
                return;
            };
            let title = self.app_window_title();
            let id = self.open_pane(event_loop, view, &title);
            self.sync_pane_context();
            id
        };
        if let Some(pane) = self.panes.get_mut(&id) {
            pane.view.adopt_preferences(&self.runtime.settings);
        }
        if let Some(panel) = companion
            && released.is_some_and(|drag| drag.resumes(id, which, panel))
            && self
                .panes
                .get(&id)
                .is_some_and(|p| !p.stowed && p.view.visible_after_restore())
            && self
                .panes
                .get(&panel)
                .is_some_and(|p| !p.stowed && p.view.visible_after_restore())
        {
            self.anchor_companion(id, panel);
            self.reveal_pane(panel);
        }
        if command == Some(FloatCommand::Focus) {
            if let Some(panel) = companion {
                self.foreground_pane(panel);
            } else if let Some(view) = self.host.workspace_float(workspace, profile, true, None) {
                let title = self.app_window_title();
                let panel = self.open_pane(event_loop, view, &title);
                self.sync_pane_context();
                self.anchor_companion(id, panel);
                self.reveal_pane(panel);
                self.foreground_pane(panel);
                companion = Some(panel);
            }
        }
        self.link_bubble_menu(id, companion);
        let open = self.chat_visible(companion);
        for pane in self.panes.values_mut() {
            if pane.view.companion_item().is_some()
                || matches!(pane.floating_place, Some(FloatingWindow::Item { .. }))
            {
                continue;
            }
            if pane.view.sync_workspace_float(true, open, reveal) {
                pane.window.request_redraw();
            }
        }
        // A taskbar activation can arrive with both the chat and its
        // bubble in the tray. Reveal only that pair, leaving Koru stowed.
        if self.panes.get(&id).is_some_and(|p| {
            (!p.stowed || floating_task)
                && p.view.visible_after_restore()
                && p.window.is_visible() != Some(true)
        }) {
            self.reveal_pane(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_drag_keeps_the_gap_and_flips_at_the_work_area_edge() {
        let drag = CompanionDrag {
            panel: WindowId::from(1u64),
            icon: WindowId::from(2u64),
            owner: FloatingWindow::Workspace(koru_core::WorkspaceId::new()),
            start: (1150, 100),
            offset: (420, 782),
        };
        let area = (-1600, 40, 0, 1040);
        let place =
            |x, y| bubble_beside_chat(area, (x, y, 500, 767), (80, 80), drag.translate(x, y), 15);
        assert_eq!(drag.translate(-1350, 80), (-930, 862));
        assert_eq!(place(-1350, 80), (-930, 862));
        assert_eq!(place(-500, 273), (-80, 178));
        assert_eq!(
            bubble_beside_chat(area, (-1600, 40, 500, 1000), (80, 80), (-1180, 1055), 15),
            (-1085, 540)
        );
        assert_eq!(
            bubble_beside_chat(area, (-1600, 40, 1600, 1000), (80, 80), (10, 1100), 15),
            (-80, 960)
        );
    }

    #[test]
    fn a_drag_only_restores_the_visible_companion_of_the_same_bubble() {
        let ws = koru_core::WorkspaceId::new();
        let shared = FloatingWindow::Workspace(ws);
        let item = || FloatingWindow::Item {
            workspace: Some(ws),
            id: uuid::Uuid::new_v4(),
        };
        let bot = item();
        assert!(owns_companion(shared, true, None));
        assert!(!owns_companion(shared, false, None));
        assert!(!owns_companion(shared, true, Some(bot)));
        assert!(owns_companion(bot, true, Some(bot)));
        assert!(!owns_companion(bot, true, Some(item())));
        assert!(!owns_companion(bot, true, None));

        let icon = WindowId::from(11u64);
        let panel = WindowId::from(12u64);
        let other = WindowId::from(13u64);
        let drag = BubbleDrag {
            icon,
            owner: shared,
            hidden: Some(panel),
        };
        assert!(drag.resumes(icon, shared, panel));
        assert!(!drag.resumes(other, shared, panel));
        assert!(!drag.resumes(icon, shared, other));
        assert!(!drag.resumes(
            icon,
            FloatingWindow::Workspace(koru_core::WorkspaceId::new()),
            panel
        ));
        assert!(
            !BubbleDrag {
                hidden: None,
                ..drag
            }
            .resumes(icon, shared, panel)
        );
        assert!(!drag.defers_position(icon));
        let personal = BubbleDrag { owner: bot, ..drag };
        assert!(personal.defers_position(icon));
        assert!(!personal.defers_position(other));
    }

    #[test]
    fn ten_slots_wrap_without_covering_the_shared_icon_or_each_other() {
        for d in [64, 96, 128] {
            let corner = (-d, 600 - d);
            let mut occupied = vec![(corner.0, corner.1, d, d)];
            for _ in 0..10 {
                let p = vacant(corner, (d, d), (-1440, 0, 0, 600), &occupied);
                let item = (p.0, p.1, d, d);
                assert!(p.0 >= -1440 && p.1 >= 0 && p.0 + d <= 0 && p.1 + d <= 600);
                assert!(occupied.iter().all(|&r| !docked_by_drop(item, r)));
                occupied.push(item);
            }
            assert!(docked_by_drop((-d + 4, 600 - d + 4, d, d), occupied[0]));
        }
    }

    #[test]
    fn resized_chat_fits_the_destination_work_area_without_losing_its_preference() {
        let preference = (720., 840.);
        let min = (320., 360.);
        let laptop = (-1280, 40, 0, 720);
        let size = companion_size(preference, min, laptop, 1.5);
        assert_eq!(size, (1080, 680));
        let (x, y) = beside(laptop, (-100, 620, 60, 60), size, 18);
        assert!(x >= -1280 && x + size.0 <= 0 && y >= 40 && y + size.1 <= 720);
        assert_eq!(fit_position(laptop, (-100, -20), size), (-1080, 40));
        assert_eq!(
            companion_size(preference, min, (0, 0, 3840, 2100), 2.),
            (1440, 1680)
        );
        assert_eq!(
            companion_size(preference, min, (0, 0, 480, 510), 2.),
            (480, 510)
        );
    }

    #[test]
    fn menu_opens_toward_the_live_or_projected_chat() {
        let icon = (440, 788, 80, 80);
        let area = (0, 0, 1920, 1040);
        let (x, y) = beside(area, icon, (500, 767), 15);
        assert_eq!(
            menu_edge(icon, (x, y, 500, 767)),
            MenuEdge::Above { align_right: true }
        );
        assert_eq!(menu_edge(icon, (130, 650, 300, 240)), MenuEdge::Left);
        assert_eq!(menu_edge(icon, (580, 650, 300, 240)), MenuEdge::Right);
        assert_eq!(
            menu_edge((0, 0, 80, 80), (0, 95, 500, 767)),
            MenuEdge::Below { align_right: false }
        );
        assert_eq!(
            menu_edge((-100, -900, 80, 80), (-520, -805, 500, 767)),
            MenuEdge::Below { align_right: true }
        );
    }

    #[test]
    fn compact_peer_flips_and_clamps_on_secondary_displays() {
        let monitor = (-1920, 0, 0, 1080);
        for (x, y) in [(-64, 900), (-1920, 0), (-1920, 500), (-64, 500)] {
            let (left, top) = beside(monitor, (x, y, 64, 64), (400, 620), 12);
            assert!(
                left >= monitor.0 && top >= 0 && left + 400 <= monitor.2 && top + 620 <= monitor.3
            );
            assert!(left + 400 <= x || left >= x + 64 || top + 620 <= y || top >= y + 64);
        }
    }
}
