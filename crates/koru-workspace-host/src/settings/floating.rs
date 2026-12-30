// SPDX-License-Identifier: MPL-2.0

//! An auxiliary window carries its own scope, even when a move arrives
//! after its workspace has stopped being the active one.

use super::{Settings, WorkspaceId, usable_window_position};
use uuid::Uuid;

const FLOATING_RAIL_W_RANGE: std::ops::RangeInclusive<f32> = 180.0..=1000.0;

/// Remembered Bots list rail state for a floating companion window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FloatingRail {
    /// Expanded Bots list (`None` = default width, `Some(w)` = user-resized width).
    Expanded(Option<f32>),
    /// Compact avatar rail.
    Compact,
    /// Completely hidden (floating companion windows only); remembers what
    /// "Show rail" restores.
    Hidden {
        restore_compact: bool,
        expanded_width: Option<f32>,
    },
}

impl Default for FloatingRail {
    fn default() -> Self {
        Self::Expanded(None)
    }
}

impl FloatingRail {
    fn parse(value: &str) -> Option<Self> {
        let valid_width = |s: &str| {
            s.parse::<f32>()
                .ok()
                .filter(|w| w.is_finite() && FLOATING_RAIL_W_RANGE.contains(w))
        };
        match value {
            "expanded" => Some(Self::Expanded(None)),
            "compact" => Some(Self::Compact),
            "hidden" => Some(Self::Hidden {
                restore_compact: false,
                expanded_width: None,
            }),
            "hidden,compact" => Some(Self::Hidden {
                restore_compact: true,
                expanded_width: None,
            }),
            _ => {
                if let Some(w) = value.strip_prefix("expanded,").and_then(valid_width) {
                    Some(Self::Expanded(Some(w)))
                } else if let Some(w) = value.strip_prefix("hidden,").and_then(valid_width) {
                    Some(Self::Hidden {
                        restore_compact: false,
                        expanded_width: Some(w),
                    })
                } else {
                    None
                }
            }
        }
    }

    fn write_line(&self, key: &str, out: &mut String) {
        use std::fmt::Write;
        match *self {
            Self::Expanded(None) => {}
            Self::Expanded(Some(w)) if w.is_finite() && FLOATING_RAIL_W_RANGE.contains(&w) => {
                let _ = writeln!(out, "floating_rail.{key}=expanded,{w}");
            }
            Self::Expanded(Some(_)) => {}
            Self::Compact => {
                let _ = writeln!(out, "floating_rail.{key}=compact");
            }
            Self::Hidden {
                restore_compact: true,
                ..
            } => {
                let _ = writeln!(out, "floating_rail.{key}=hidden,compact");
            }
            Self::Hidden {
                restore_compact: false,
                expanded_width: Some(w),
            } if w.is_finite() && FLOATING_RAIL_W_RANGE.contains(&w) => {
                let _ = writeln!(out, "floating_rail.{key}=hidden,{w}");
            }
            Self::Hidden {
                restore_compact: false,
                ..
            } => {
                let _ = writeln!(out, "floating_rail.{key}=hidden");
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum FloatingWindow {
    Support,
    /// The shared bubble for a workspace.
    Workspace(WorkspaceId),
    /// A separate bubble. A profile-wide item has no workspace.
    Item {
        workspace: Option<WorkspaceId>,
        id: Uuid,
    },
}

impl FloatingWindow {
    pub(crate) fn item_in(self, current: WorkspaceId) -> Option<Uuid> {
        match self {
            Self::Item { workspace, id } if workspace.is_none_or(|ws| ws == current) => Some(id),
            _ => None,
        }
    }

    pub(crate) fn workspace(self) -> Option<WorkspaceId> {
        match self {
            Self::Support => None,
            Self::Workspace(id) => Some(id),
            Self::Item { workspace, .. } => workspace,
        }
    }

    pub(crate) fn find_in<T>(
        self,
        mut panes: impl Iterator<Item = (Option<Self>, T)>,
    ) -> Option<T> {
        panes.find_map(|(identity, pane)| (identity == Some(self)).then_some(pane))
    }

    pub(crate) fn needs_shape(self) -> bool {
        self != Self::Support
    }

    /// Keep the support icon's original inset above the taskbar. The shared
    /// bubble leaves room for it when both windows are present.
    pub(crate) fn corner(
        self,
        origin: (i32, i32),
        screen: (u32, u32),
        scale: f64,
        size: (f32, f32),
        support_height: Option<f32>,
    ) -> (i32, i32) {
        let px = |n: f32| (f64::from(n) * scale).round() as i32;
        let margin = px(24.);
        let above = match (self, support_height) {
            (Self::Workspace(_), Some(h)) => px(h) + margin,
            _ => 0,
        };
        (
            origin.0 + (screen.0 as i32 - px(size.0) - margin).max(0),
            origin.1
                + (screen.1 as i32 - px(size.1) - margin - (48.0 * scale) as i32 - above).max(0),
        )
    }

    fn parse(suffix: &str) -> Option<Self> {
        let Some((scope, id)) = suffix.split_once('.') else {
            return Some(Self::Workspace(WorkspaceId::parse(suffix)?));
        };
        let workspace = match scope {
            "profile" => None,
            s => Some(WorkspaceId::parse(s)?),
        };
        Some(Self::Item {
            workspace,
            id: id.parse().ok()?,
        })
    }
}

impl Settings {
    /// Carry a personal icon's last place through a scope change, without
    /// making another pin at the workspace where the change was observed.
    pub(crate) fn pin_item(
        &mut self,
        id: Uuid,
        home: WorkspaceId,
        profile: bool,
    ) -> FloatingWindow {
        let item = FloatingWindow::Item {
            workspace: (!profile).then_some(home),
            id,
        };
        let old = self
            .floating_items
            .iter()
            .copied()
            .find(|key| matches!(key, FloatingWindow::Item { id: other, .. } if *other == id))
            .unwrap_or(FloatingWindow::Item {
                workspace: profile.then_some(home),
                id,
            });
        if old != item {
            let moved = self.floating_items.remove(&old);
            if let Some(at) = self.floating_places.remove(&old)
                && (moved || !self.floating_places.contains_key(&item))
            {
                self.floating_places.insert(item, at);
            }
            if let Some(size) = self.floating_sizes.remove(&old)
                && (moved || !self.floating_sizes.contains_key(&item))
            {
                self.floating_sizes.insert(item, size);
            }
            if let Some(rail) = self.floating_rails.remove(&old)
                && (moved || !self.floating_rails.contains_key(&item))
            {
                self.floating_rails.insert(item, rail);
            }
        }
        if profile {
            self.floating_homes.insert(id, home);
        } else {
            self.floating_homes.remove(&id);
        }
        self.floating_items.insert(item);
        item
    }

    pub(crate) fn unpin_item(&mut self, item: FloatingWindow, forget: bool) {
        if self.floating_items.remove(&item)
            && let FloatingWindow::Item { id, .. } = item
        {
            self.floating_homes.remove(&id);
            if forget {
                self.floating_places.remove(&item);
                self.floating_sizes.remove(&item);
                self.floating_rails.remove(&item);
            }
        }
    }

    pub(crate) fn choose_workspace_float(
        &mut self,
        workspace: WorkspaceId,
        command: Option<crate::FloatCommand>,
    ) -> bool {
        use crate::FloatCommand;
        match command {
            Some(FloatCommand::Show | FloatCommand::Focus | FloatCommand::Dock) => {
                self.floating_default = command != Some(FloatCommand::Dock);
                self.floating_enabled
                    .insert(workspace, self.floating_default);
                self.floating_default
            }
            _ if self.floating_default => *self.floating_enabled.entry(workspace).or_insert(true),
            _ => self
                .floating_enabled
                .get(&workspace)
                .copied()
                .unwrap_or(false),
        }
    }

    pub fn floating_position(&self, which: FloatingWindow) -> Option<(i32, i32)> {
        match which {
            FloatingWindow::Support => self.floating_pos,
            key => self.floating_places.get(&key).copied(),
        }
    }

    pub fn remember_floating(&mut self, which: FloatingWindow, pos: (i32, i32)) {
        if !usable_window_position(pos.0, pos.1) {
            return;
        }
        match which {
            FloatingWindow::Support => self.floating_pos = Some(pos),
            key => {
                self.floating_places.insert(key, pos);
            }
        }
    }

    /// A caption-sized grip can be wider than a whole bubble. Require its
    /// center to be on a monitor so the user can still pick it up.
    pub(crate) fn restore_floating(
        &self,
        which: FloatingWindow,
        size: (f32, f32),
        monitors: impl IntoIterator<Item = ((i32, i32, i32, i32), f64)>,
    ) -> Option<(i32, i32)> {
        let (x, y) = self.floating_position(which)?;
        if usable_window_position(x, y)
            && monitors.into_iter().any(|((l, t, r, b), scale)| {
                let cx = f64::from(x) + f64::from(size.0) * scale / 2.0;
                let cy = f64::from(y) + f64::from(size.1) * scale / 2.0;
                (f64::from(l)..f64::from(r)).contains(&cx)
                    && (f64::from(t)..f64::from(b)).contains(&cy)
            })
        {
            return Some((x, y));
        }
        tracing::warn!(target: "koru::bubble", ?which, "saved position is off screen");
        None
    }

    pub(super) fn read_floating_place(&mut self, key: &str, value: &str) {
        let Some((kind, suffix)) = key.split_once('.') else {
            return;
        };
        let Some(which) = FloatingWindow::parse(suffix) else {
            return;
        };
        if kind == "floating_rail" {
            if let Some(rail) = FloatingRail::parse(value) {
                if rail == FloatingRail::Expanded(None) {
                    self.floating_rails.remove(&which);
                } else {
                    self.floating_rails.insert(which, rail);
                }
            }
            return;
        }
        let Some((x, y)) = value.split_once(',') else {
            return;
        };
        if kind == "floating_size" {
            if let (Ok(w), Ok(h)) = (x.parse(), y.parse())
                && super::usable_window_size(w, h, (1., 1.))
            {
                self.floating_sizes.insert(which, (w, h));
            }
        } else if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
            self.remember_floating(which, (x, y));
        }
    }

    pub(super) fn write_floating_places(&self, out: &mut String) {
        use std::fmt::Write;
        let key = |which| {
            Some(match which {
                // Support still belongs exclusively to the window row.
                FloatingWindow::Support => return None,
                FloatingWindow::Workspace(ws) => ws.to_storage(),
                FloatingWindow::Item { workspace, id } => {
                    let scope =
                        workspace.map_or_else(|| "profile".to_string(), |ws| ws.to_storage());
                    format!("{scope}.{id}")
                }
            })
        };
        for (&which, &(x, y)) in &self.floating_places {
            if let Some(key) = key(which) {
                let _ = writeln!(out, "floating.{key}={x},{y}");
            }
        }
        for (&which, &(w, h)) in &self.floating_sizes {
            if let Some(key) = key(which) {
                let _ = writeln!(out, "floating_size.{key}={w},{h}");
            }
        }
        for (&which, rail) in &self.floating_rails {
            if let Some(key) = key(which) {
                rail.write_line(&key, out);
            }
        }
    }
}

#[cfg(test)]
mod tests;
