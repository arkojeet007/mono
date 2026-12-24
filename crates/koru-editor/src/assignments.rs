// SPDX-License-Identifier: MPL-2.0

//! Live, window-local assignment captions. Nothing here edits the document.

use crate::{body::Body, view_state::ViewState};
use koru_core::{AttrId, Node, NodeId};
use koru_draw::geometry::Rect;
use koru_draw::pill::AssignmentMark;
use koru_draw::pill::{PillKind, PillTextStyle};
use std::collections::HashMap;
use uuid::Uuid;

/// The two independent controls share one inline box. Bounds are in the
/// host view's coordinates, including the current scroll and text inset.
#[derive(Clone, Copy, Debug)]
pub struct Split {
    pub thread: Uuid,
    pub bot: Rect,
    pub artifact: Rect,
    pub focus: Option<bool>,
}

/// One visible occurrence, including authored links before the first Bot
/// response. A split occurrence has two buttons and one shared menu.
pub struct AssignmentControl {
    pub attr: AttrId,
    pub thread: Uuid,
    pub label: String,
    pub bot: Rect,
    pub split: Option<Split>,
    pub focus: Option<bool>,
}

pub(crate) fn visible_controls(body: &Body, view: &ViewState) -> Vec<AssignmentControl> {
    let mut result = Vec::new();
    for entry in body.assignments.values() {
        let Some(row) = body.rows.get(entry.index) else {
            continue;
        };
        let y = row.y - view.scroll;
        if y > view.viewport.1 || y + row.layout.height() < 0. {
            continue;
        }
        crate::rowlayout::visit_pills(
            row,
            &view.engine.pills,
            |attr, info, visual, x, dy, w, h| {
                let Some(thread) = body.assignment_behind(entry.index, attr) else {
                    return;
                };
                let rect = Rect::new(view.content_x + row.text_x() + x, y + dy, w, h);
                let focus = (view.selected_pill == Some((entry.index, attr)))
                    .then_some(view.artifact_selected);
                let split = Split::measured(thread, rect, visual, focus);
                result.push(AssignmentControl {
                    attr,
                    thread,
                    label: info.label.clone(),
                    bot: split.map_or(rect, |s| s.bot),
                    split,
                    focus: focus.map(|a| a && split.is_some()),
                });
            },
        );
    }
    result.sort_by(|a, b| {
        a.bot
            .y
            .total_cmp(&b.bot.y)
            .then_with(|| a.bot.x.total_cmp(&b.bot.x))
    });
    result
}

impl Split {
    pub fn measured(
        thread: Uuid,
        rect: Rect,
        visual: &koru_draw::pill::PillVisual,
        focus: Option<bool>,
    ) -> Option<Self> {
        let artifact = visual.artifact_rect(rect)?;
        Some(Self {
            thread,
            bot: Rect::new(rect.x, rect.y, artifact.x - rect.x, rect.h),
            artifact,
            focus,
        })
    }
}

pub(crate) fn split(body: &Body, view: &ViewState, row: usize, attr: AttrId) -> Option<Split> {
    let thread = body.assignment_behind(row, attr)?;
    let line = body.rows.get(row)?;
    let mut split = None;
    crate::rowlayout::visit_pills(line, &view.engine.pills, |id, _, visual, x, y, w, h| {
        if id == attr {
            let rect = Rect::new(
                view.content_x + line.text_x() + x,
                line.y - view.scroll + y,
                w,
                h,
            );
            split = Split::measured(
                thread,
                rect,
                visual,
                (view.selected_pill == Some((row, id))).then_some(view.artifact_selected),
            );
        }
    });
    split
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Caption {
    pub mark: AssignmentMark,
    pub avatar: koru_draw::pill::AssignmentFaces,
    pub origin: Option<NodeId>,
    pub label: String,
    pub linked: String,
}

impl Caption {
    pub fn on(&self, node: NodeId) -> &str {
        if self.origin == Some(node) {
            &self.label
        } else {
            &self.linked
        }
    }
}

pub(crate) struct AssignmentRow {
    pub index: usize,
    anchors: Vec<(AttrId, Uuid, String)>,
}

impl Body {
    /// Adding another copy of a known thread doesn't change the set the
    /// worker subscribes to. Give new anchors the current local caption too.
    pub(crate) fn row_pills(
        &self,
        ws: &koru_core::WorkspaceDoc,
        node: &Node,
    ) -> HashMap<AttrId, koru_draw::pill::PillInfo> {
        let mut pills = crate::pillinfo::info_for_node(ws, node);
        if !self.entity_folders.is_empty() {
            crate::pillinfo::mark_folders(&mut pills, &self.entity_folders);
        }
        if !self.assignment_captions.is_empty() {
            for attr in node.content.attrs() {
                if let Some(thread) = koru_core::attributes::assignment_thread(attr)
                    && let Some(caption) = self.assignment_captions.get(&thread)
                    && let Some(info) = pills.get_mut(&attr.id)
                {
                    caption.on(node.id).clone_into(&mut info.label);
                    info.kind = PillKind::Assignment(caption.avatar, caption.mark);
                }
            }
        }
        pills
    }

    pub(crate) fn index_assignments(
        &mut self,
        node: &Node,
        index: usize,
        runs: &[koru_core::TextRun],
    ) {
        let anchors: Vec<_> = node
            .content
            .attrs()
            .iter()
            .filter_map(|attr| {
                let thread = koru_core::attributes::assignment_thread(attr)?;
                if node.content.as_text().is_some() && !runs.iter().any(|r| r.pill == Some(attr.id))
                {
                    return None;
                }
                Some((attr.id, thread, attr.label.clone().unwrap_or_default()))
            })
            .collect();
        if anchors.is_empty() {
            self.assignments.remove(&node.id);
        } else {
            self.assignments
                .insert(node.id, AssignmentRow { index, anchors });
        }
    }

    pub fn assignment_threads(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.assignments
            .values()
            .flat_map(|entry| entry.anchors.iter().map(|(_, thread, _)| *thread))
    }

    pub(crate) fn assignment_behind(&self, row: usize, attr: AttrId) -> Option<Uuid> {
        self.assignments
            .get(&self.rows.get(row)?.id)?
            .anchors
            .iter()
            .find_map(|(id, thread, _)| (*id == attr).then_some(*thread))
    }
}

/// Measure using the same font, title step and inline-box dimensions as
/// build_row. Even an equal-size replacement needs its own cached visual.
pub(crate) fn project(
    body: &mut Body,
    view: &mut ViewState,
    captions: &HashMap<Uuid, Caption>,
) -> bool {
    if body.assignment_captions != *captions {
        body.assignment_captions.clone_from(captions);
    }
    let mut changed = false;
    let mut dirty = Vec::new();
    for (&node, entry) in &body.assignments {
        let Some(row) = body.rows.get_mut(entry.index).filter(|row| row.id == node) else {
            continue;
        };
        let step = row.type_step();
        let style = PillTextStyle::new(step.size, step.size * step.line_height)
            .with_stack(row.font_choice().stack())
            .with_assignment_width(row.assignment_width);
        let mut resized = false;
        for (id, thread, fallback) in &entry.anchors {
            let Some(info) = row.pills.get_mut(id) else {
                continue;
            };
            let (avatar, label) = captions
                .get(thread)
                .map_or((0.into(), fallback.as_str()), |caption| {
                    (caption.avatar, caption.on(node))
                });
            let kind = PillKind::Assignment(
                avatar,
                captions
                    .get(thread)
                    .map_or(AssignmentMark::None, |c| c.mark),
            );
            if info.label == label && info.kind == kind {
                continue;
            }
            let before = view
                .engine
                .measure_pill_with_style(info.kind, &info.label, None, style);
            let after = view
                .engine
                .measure_pill_with_style(kind, label, None, style);
            resized |= before != after;
            info.kind = kind;
            label.clone_into(&mut info.label);
            changed = true;
        }
        if resized {
            dirty.push(node);
        }
    }
    for node in dirty {
        body.mark_row_dirty(node);
    }
    changed
}

#[cfg(test)]
mod tests;
