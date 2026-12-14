// SPDX-License-Identifier: MPL-2.0

//! Assignment anchors. A removed anchor can leave its
//! attribute behind. Neither inspecting a text node nor replaying changes
//! should create a missing text container.

use super::*;
use crate::attributes::{ROLE_BOT_ASSIGNMENT, assignment_thread};
use loro::{
    ContainerID, ContainerTrait, JsonMapOp, JsonOpContent, JsonTextOp, JsonTreeOp, VersionVector,
};

fn node(doc: &WorkspaceDoc, origin: Option<NodeId>) -> Option<NodeId> {
    origin.or_else(|| {
        doc.children(Parent::Root)
            .ok()?
            .into_iter()
            .find(|id| doc.kind_of(*id) == Some(Kind::Document))
    })
}

impl WorkspaceDoc {
    /// Remove exactly the reference selected in the editor or a projected
    /// Tasks row. Resolve the byte offset again after intervening edits.
    /// A stale menu never falls back to another copy of the same thread.
    pub fn remove_assignment(&mut self, id: NodeId, attr: AttrId, thread: Uuid) -> Result<()> {
        let stale = StoreError::Malformed("assignment reference unavailable");
        if !self.compatibility().writable()
            || self.in_trash(id)
            || self
                .nodes()
                .is_node_deleted(&self.tree_id(id)?)
                .unwrap_or(true)
        {
            return Err(stale);
        }
        let row = self.read(id)?;
        if !row
            .content
            .attrs()
            .iter()
            .any(|a| a.id == attr && assignment_thread(a) == Some(thread))
        {
            return Err(stale);
        }
        if row.content.as_text().is_none() {
            return self.remove_attr(id, attr);
        }
        let run = self
            .runs(id)?
            .into_iter()
            .find(|r| r.pill == Some(attr) && r.text == ANCHOR_STR)
            .ok_or(stale)?;
        self.edit_group(|doc| doc.delete_text(id, run.start.get()..run.end.get()))
    }
}

fn assignments(doc: &WorkspaceDoc, id: NodeId) -> HashSet<Uuid> {
    let Ok(tid) = doc.tree_id(id) else {
        return HashSet::new();
    };
    let tree = doc.nodes();
    if tree.is_node_deleted(&tid).unwrap_or(true) || doc.in_trash(id) {
        return HashSet::new();
    }
    let Ok(meta) = tree.get_meta(tid) else {
        return HashSet::new();
    };
    let blob = meta.get(K_BLOB).is_some();
    let anchors: HashSet<_> = if blob {
        HashSet::new()
    } else {
        doc.existing_runs(id)
            .unwrap_or_default()
            .into_iter()
            .filter(|run| run.text.contains(ANCHOR_STR))
            .filter_map(|run| run.pill)
            .collect()
    };
    read_attrs(&meta)
        .iter()
        .filter(|a| blob || anchors.contains(&a.id))
        .filter_map(assignment_thread)
        .collect()
}

/// Detached, read-only replica. Keep locators across deletion for undo.
/// Unlike an editor it has no blob cache or layout to refresh on import.
pub struct AssignmentReplica(WorkspaceDoc);

impl AssignmentReplica {
    pub fn seed(bytes: &[u8]) -> Result<Self> {
        let doc = LoroDoc::new();
        configure_styles(&doc);
        if doc.import(bytes)?.pending.is_some() {
            return Err(StoreError::Malformed("incomplete assignment snapshot"));
        }
        Ok(Self(WorkspaceDoc::adopt(doc)?))
    }

    pub fn version(&self) -> VersionVector {
        self.0.version()
    }

    /// A missing ancestor means discard this replica and seed again.
    pub fn advance(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        let doc = &mut self.0;
        let before = doc.version();
        if doc.doc.import(bytes)?.pending.is_some() {
            return Err(StoreError::Malformed("incomplete assignment delta"));
        }
        let tree = doc.nodes();
        for change in doc
            .doc
            .export_json_updates_without_peer_compression(&before, &doc.version())
            .changes
        {
            for op in change.ops {
                if let JsonOpContent::Tree(
                    JsonTreeOp::Create { target, .. } | JsonTreeOp::Move { target, .. },
                ) = op.content
                    && op.container == tree.id()
                    && let Ok(meta) = tree.get_meta(target)
                    && let Some(id) = read_node_id(&meta)
                {
                    doc.index.insert(
                        id,
                        NodeLocator {
                            tree: target,
                            blob_hash: None,
                        },
                    );
                }
            }
        }
        Ok(())
    }

    /// Distinguish a removed origin from a live node with a removed link.
    pub fn origin_node(&self, origin: Option<NodeId>) -> Option<NodeId> {
        let id = node(&self.0, origin)?;
        let tid = self.0.tree_id(id).ok()?;
        (!self.0.nodes().is_node_deleted(&tid).unwrap_or(true) && !self.0.in_trash(id))
            .then_some(id)
    }

    pub fn present(&self, origin: Option<NodeId>, thread: Uuid) -> bool {
        node(&self.0, origin).is_some_and(|id| assignments(&self.0, id).contains(&thread))
    }
}

/// Route only operations on watched containers. A comparison of final
/// state alone loses a restore followed by removal in the same frame.
#[derive(Default)]
pub struct AssignmentWatch {
    nodes: HashMap<NodeId, Vec<Uuid>>,
    containers: HashMap<ContainerID, NodeId>,
    ancestry: HashMap<TreeID, HashSet<NodeId>>,
    last_live_seen: HashSet<Uuid>,
    assignment_attrs: HashMap<NodeId, HashSet<AttrId>>,
    seeded_at: Option<VersionVector>,
}

#[derive(Default)]
pub struct AssignmentTouches {
    pub local: HashSet<Uuid>,
    pub external: HashSet<Uuid>,
    pub discover: bool,
}

impl AssignmentWatch {
    pub fn track(
        &mut self,
        doc: &WorkspaceDoc,
        origins: impl IntoIterator<Item = (Uuid, Option<NodeId>)>,
    ) {
        *self = Self::default();
        self.seeded_at = Some(doc.version());
        for (thread, origin) in origins {
            if let Some(id) = node(doc, origin) {
                self.nodes.entry(id).or_default().push(thread);
            }
        }
        for id in self.nodes.keys().copied().collect::<Vec<_>>() {
            self.index(doc, id);
            let linked = assignments(doc, id);
            self.last_live_seen
                .extend(self.nodes[&id].iter().filter(|t| linked.contains(t)));
        }
    }

    fn index(&mut self, doc: &WorkspaceDoc, id: NodeId) {
        let Ok(tid) = doc.tree_id(id) else { return };
        for ancestor in std::iter::once(id).chain(doc.ancestors(id).unwrap_or_default()) {
            if let Ok(tree) = doc.tree_id(ancestor) {
                self.ancestry.entry(tree).or_default().insert(id);
            }
        }
        let Ok(meta) = doc.nodes().get_meta(tid) else {
            return;
        };
        self.containers.insert(meta.id(), id);
        self.assignment_attrs.insert(
            id,
            read_attrs(&meta)
                .iter()
                .filter(|a| assignment_thread(a).is_some())
                .map(|a| a.id)
                .collect(),
        );
        for key in [K_ATTRS, K_TEXT] {
            if let Some(ValueOrContainer::Container(c)) = meta.get(key) {
                self.containers.insert(c.id(), id);
            }
        }
    }

    /// Inspect just the operations since the previous live frontier.
    /// Plain insertions, even in the same row, require no node reads.
    pub fn changes(
        &mut self,
        doc: &WorkspaceDoc,
        from: &VersionVector,
        to: &VersionVector,
    ) -> AssignmentTouches {
        let mut out = AssignmentTouches::default();
        // During initial discovery the live document can change while
        // the Store read is in flight. Its deleted attribute ids then
        // predate this index. Inspect those once, even if absent now.
        let catching_up = self.seeded_at.take().is_some_and(|v| &v != from);
        let mut assigned = [false; 2];
        let mut candidates: HashMap<(NodeId, bool), bool> = HashMap::new();
        let mut structure = HashMap::new();
        for change in doc
            .doc
            .export_json_updates_without_peer_compression(from, to)
            .changes
        {
            let local = change.id.peer == doc.peer_id();
            for op in change.ops {
                let id = self.containers.get(&op.container).copied();
                let forced = match op.content {
                    JsonOpContent::Tree(
                        JsonTreeOp::Create { target, .. }
                        | JsonTreeOp::Move { target, .. }
                        | JsonTreeOp::Delete { target },
                    ) => {
                        structure.insert(target, local);
                        if let Some(ids) = self.ancestry.get(&target) {
                            for id in ids {
                                candidates.insert((*id, local), true);
                            }
                        }
                        continue;
                    }
                    JsonOpContent::Map(JsonMapOp::Insert {
                        key,
                        value: LoroValue::String(role),
                    }) if key == K_ATTR_ROLE && role.as_str() == ROLE_BOT_ASSIGNMENT => {
                        assigned[usize::from(local)] = true;
                        out.discover |= !local;
                        continue;
                    }
                    JsonOpContent::Map(
                        JsonMapOp::Insert { key, .. } | JsonMapOp::Delete { key },
                    ) => {
                        if let Some(attr) = AttrId::parse(&key) {
                            catching_up
                                || id
                                    .and_then(|node| self.assignment_attrs.get(&node))
                                    .is_some_and(|ids| ids.contains(&attr))
                        } else if key == K_ATTRS || key == K_TEXT || key == K_TRASHED_AT {
                            false
                        } else {
                            continue;
                        }
                    }
                    JsonOpContent::Text(JsonTextOp::Mark { style_key, .. })
                        if style_key == PILL_KEY =>
                    {
                        false
                    }
                    JsonOpContent::Text(JsonTextOp::Delete { .. }) => false,
                    JsonOpContent::Text(JsonTextOp::Insert { text, .. })
                        if text.contains(ANCHOR_STR) =>
                    {
                        false
                    }
                    _ => continue,
                };
                if let Some(id) = id {
                    *candidates.entry((id, local)).or_default() |= forced
                }
            }
        }
        if !structure.is_empty() {
            for id in self.nodes.keys() {
                if let Ok(tid) = doc.tree_id(*id)
                    && let Some(&local) = structure.get(&tid)
                {
                    candidates.insert((*id, local), true);
                }
            }
            // Moving an origin changes which future ancestor deletes affect
            // it. Never accumulate old paths for the life of a long-open tab.
            if !candidates.is_empty() {
                self.ancestry.clear();
                self.containers.clear();
                for id in self.nodes.keys().copied().collect::<Vec<_>>() {
                    self.index(doc, id);
                }
            }
        }
        // Local edits and an incoming frame may touch the same row in
        // one pass. Compare both to the same previous membership before
        // updating it. A known assignment operation wins over incidental
        // text deletes from the other side.
        let mut rows: HashMap<NodeId, [Option<bool>; 2]> = HashMap::new();
        for ((id, local), forced) in candidates {
            let side = usize::from(local);
            rows.entry(id).or_default()[side] = Some(forced || assigned[side]);
        }
        for (id, sides) in rows {
            let now = assignments(doc, id);
            self.index(doc, id);
            for thread in &self.nodes[&id] {
                let present = now.contains(thread);
                let changed = present != self.last_live_seen.contains(thread);
                let touched = |side: usize| {
                    sides[side]
                        .is_some_and(|forced| forced || (changed && sides[1 - side] != Some(true)))
                };
                if touched(1) {
                    out.local.insert(*thread);
                }
                if touched(0) {
                    out.external.insert(*thread);
                }
                if present {
                    self.last_live_seen.insert(*thread);
                } else {
                    self.last_live_seen.remove(thread);
                }
            }
        }
        out
    }
}
