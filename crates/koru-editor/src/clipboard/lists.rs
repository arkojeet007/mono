// SPDX-License-Identifier: MPL-2.0

//! List structure across copy and paste.
//!
//! In Koru's tree (ADR-45), a single-style list is **one** `Kind::ListBlock`
//! container whose items nest directly under their parent `Paragraph` (via
//! `Tab` / `WorkspaceDoc::indent`). A nested `Kind::ListBlock` exists only when
//! a sub-list switches marker style (e.g., bullets inside a numbered list) or
//! arrives from an older importer.
//!
//! Reading and rebuilding list nesting therefore belong in one place:
//! - [`list_spec_of`] reads an item's effective style and its true visible
//!   nesting depth under its outermost `ListBlock` for **both** shapes.
//! - [`normalize_list_depths`] rebases each copied list run to zero so copying
//!   a nested sub-list keeps siblings as siblings.
//! - [`ListPasteStack`] rebuilds lists for both internal Koru→Koru paste and
//!   external rich paste (`paste_rich`), placing same-style nested items as
//!   direct children and splicing cleanly into an existing matching list.

use koru_core::NodeId;
use koru_core::node::{Kind, ListStyle, Node};
use koru_core::schema::{Parent, WorkspaceDoc};

use super::CopiedRow;

#[cfg(test)]
mod tests;

/// How a copied list item nests, matching shell [`RichListSpec`](koru_workspace_host::RichListSpec).
///
/// Style lives on the invisible `ListBlock` container in the model; items are
/// ordinary paragraphs. The clipboard carries both so paste can rebuild the
/// structure — without this, Koru→Koru paste dropped every bullet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopiedListSpec {
    pub style: ListStyle,
    /// Nest level inside the copied list run (0 = shallowest level in that run).
    pub depth: u16,
}

/// The list membership of `id` within `root`: the style of its innermost
/// enclosing `ListBlock`, and its nesting depth beneath its outermost
/// `ListBlock` (counting only visible item ancestors, not `ListBlock` or
/// `Callout` containers).
///
/// Reads from the document tree rather than `Body::rows`, so it works identically
/// for direct-child nesting (`Tab`), nested `ListBlock` containers, mixtures of
/// both, and hidden completed children carried along on cut/copy.
pub(crate) fn list_spec_of(
    ws: &WorkspaceDoc,
    id: NodeId,
    root: Option<NodeId>,
) -> Option<CopiedListSpec> {
    let mut style: Option<ListStyle> = None;
    let mut non_containers_since_id: u16 = 0;
    let mut depth_under_outermost_list: u16 = 0;
    let mut at = id;
    while let Ok(Parent::Node(p)) = ws.parent(at) {
        let kind = ws.kind_of(p);
        if kind == Some(Kind::Document) {
            break;
        }
        if kind == Some(Kind::ListBlock) {
            if style.is_none() {
                style = Some(
                    ws.read(p)
                        .ok()
                        .and_then(|n| n.meta.list_style)
                        .unwrap_or(ListStyle::Bullet),
                );
            }
            depth_under_outermost_list = non_containers_since_id;
        } else if !matches!(kind, Some(Kind::Callout)) {
            non_containers_since_id = non_containers_since_id.saturating_add(1);
        }
        if root == Some(p) {
            break;
        }
        at = p;
    }
    style.map(|style| CopiedListSpec {
        style,
        depth: depth_under_outermost_list,
    })
}

/// The effective [`ListStyle`] inherited by a direct child inserted under
/// `parent`, or `None` when `parent` is not inside a list within `root`.
pub fn enclosing_list_style(
    ws: &WorkspaceDoc,
    parent: Parent,
    root: Option<NodeId>,
) -> Option<ListStyle> {
    let Parent::Node(p) = parent else {
        return None;
    };
    if ws.kind_of(p) == Some(Kind::ListBlock) {
        return Some(
            ws.read(p)
                .ok()
                .and_then(|n| n.meta.list_style)
                .unwrap_or(ListStyle::Bullet),
        );
    }
    if root == Some(p) {
        return None;
    }
    list_spec_of(ws, p, root).map(|spec| spec.style)
}

/// Non-container (`!ListBlock && !Callout`) ancestors strictly between `id` and
/// `ancestor`, so invisible containers never inflate a copied row's outline depth.
pub(crate) fn non_container_ancestors_under(
    ws: &WorkspaceDoc,
    id: NodeId,
    ancestor: NodeId,
) -> u16 {
    let mut n = 0u16;
    let mut at = id;
    while let Ok(Parent::Node(p)) = ws.parent(at) {
        if p == ancestor {
            break;
        }
        if !matches!(ws.kind_of(p), Some(Kind::ListBlock | Kind::Callout)) {
            n = n.saturating_add(1);
        }
        at = p;
    }
    n
}

/// Rebase each contiguous list run (within the same callout context) so its
/// shallowest item sits at depth `0`.
///
/// Without this, copying two sibling sub-bullets at depth 1 puts `[1, 1]` on
/// the clipboard; clamping the first to `0` and the second to `min(1, 1) = 1`
/// turns the second sibling into a child of the first on both Koru paste and
/// CF_HTML export.
pub(crate) fn normalize_list_depths(rows: &mut [CopiedRow]) {
    let mut i = 0;
    while i < rows.len() {
        if rows[i].list.is_none() {
            i += 1;
            continue;
        }
        let callout = rows[i].callout.clone();
        let mut end = i + 1;
        while end < rows.len() && rows[end].list.is_some() && rows[end].callout == callout {
            end += 1;
        }
        let min_depth = rows[i..end]
            .iter()
            .filter_map(|row| row.list.map(|spec| spec.depth))
            .min()
            .unwrap_or(0);
        if min_depth > 0 {
            for row in &mut rows[i..end] {
                if let Some(spec) = &mut row.list {
                    spec.depth = spec.depth.saturating_sub(min_depth);
                }
            }
        }
        i = end;
    }
}

#[derive(Clone, Copy, Debug)]
enum LevelTarget {
    /// Insert through the caller's top-level insertion cursor (splicing into an
    /// existing matching-style list at the paste anchor's parent).
    TopCursor,
    /// Append directly under this node — either a `ListBlock` container created
    /// for this level or the parent item for same-style direct-child nesting.
    Under(NodeId),
}

struct Level {
    target: LevelTarget,
    style: ListStyle,
    parent_item: Option<NodeId>,
    last_item: Option<NodeId>,
}

/// Shared list-rebuilding stack for both internal Koru→Koru paste
/// (`clipboard::paste_rows`) and external rich paste (`BuiltInDocument::paste_rich`).
///
/// Keeps ADR-45's canonical shape:
/// - Same-style nested items become direct children of their parent item
///   (matching `Tab`), so `Enter`, `Shift+Tab`, `Backspace`, and style toggles
///   work identically on pasted lists and typed lists.
/// - A nested `ListBlock` is created only when a nested level changes marker
///   style (e.g., bullets under a numbered item).
/// - Pasting into an existing matching-style list (outside a pasted callout
///   box) splices items directly at the insertion cursor instead of nesting a
///   `ListBlock` inside a `ListBlock`.
pub struct ListPasteStack {
    enclosing_style: Option<ListStyle>,
    levels: Vec<Level>,
}

impl ListPasteStack {
    pub fn new(enclosing_style: Option<ListStyle>) -> Self {
        Self {
            enclosing_style,
            levels: Vec::new(),
        }
    }

    /// End the current list run (called when a non-list block or a callout
    /// boundary arrives).
    pub fn clear(&mut self) {
        self.levels.clear();
    }

    /// Record that the first pasted list item reused an existing blank list
    /// item (`anchor`) inside the matching enclosing list.
    pub fn seed_reused_root(&mut self, style: ListStyle, anchor: NodeId) {
        self.levels.clear();
        self.levels.push(Level {
            target: LevelTarget::TopCursor,
            style,
            parent_item: None,
            last_item: Some(anchor),
        });
    }

    /// Insert one list item at `(style, spec_depth)`, opening any needed
    /// `ListBlock` container (recorded in `created`) and returning the inserted
    /// item's [`NodeId`].
    ///
    /// `callout` is the open callout box the item belongs inside, if any.
    /// `place_top` inserts a top-level node (either a new root `ListBlock` or a
    /// spliced item) at the caller's current insertion cursor.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_item(
        &mut self,
        ws: &mut WorkspaceDoc,
        style: ListStyle,
        spec_depth: u16,
        callout: Option<NodeId>,
        item: Node,
        mut place_top: impl FnMut(&mut WorkspaceDoc, Node) -> Option<NodeId>,
        created: &mut Vec<NodeId>,
    ) -> Option<NodeId> {
        // Ragged payloads cannot skip a level: clamp to the number of open
        // levels so every nested item has a real parent item above it.
        let mut depth = (spec_depth as usize).min(self.levels.len());
        let mut parent_item = if depth == 0 {
            None
        } else {
            self.levels.get(depth - 1).and_then(|level| level.last_item)
        };
        if depth > 0 && parent_item.is_none() {
            depth = 0;
            parent_item = None;
        }

        self.levels.truncate((depth + 1).min(self.levels.len()));
        let reusable = self
            .levels
            .get(depth)
            .is_some_and(|level| level.style == style && level.parent_item == parent_item);
        if !reusable {
            self.levels.truncate(depth);
            let inherited_style = if depth > 0 {
                self.levels.get(depth - 1).map(|level| level.style)
            } else if callout.is_none() {
                self.enclosing_style
            } else {
                None
            };
            let target = if inherited_style == Some(style) {
                match parent_item {
                    Some(parent) => LevelTarget::Under(parent),
                    None => LevelTarget::TopCursor,
                }
            } else {
                let list_node = Node::list_block().ok()?;
                let list_id = if let Some(parent) = parent_item.or(callout) {
                    ws.insert(Parent::Node(parent), list_node).ok()?
                } else {
                    place_top(ws, list_node)?
                };
                let _ = ws.set_list_style(list_id, Some(style));
                created.push(list_id);
                LevelTarget::Under(list_id)
            };
            self.levels.push(Level {
                target,
                style,
                parent_item,
                last_item: None,
            });
        }

        let id = match self.levels[depth].target {
            LevelTarget::TopCursor => place_top(ws, item)?,
            LevelTarget::Under(container) => ws.insert(Parent::Node(container), item).ok()?,
        };
        self.levels[depth].last_item = Some(id);
        self.levels.truncate(depth + 1);
        created.push(id);
        Some(id)
    }
}
