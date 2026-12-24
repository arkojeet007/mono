// SPDX-License-Identifier: MPL-2.0

//! AccessKit runs cached from the editor's already prepared block layouts.
//! This module has no font context and cannot trigger layout or read a file.
//!
//! The editor lays its text out in blocks ([`BlockTextArea`]), so the runs are
//! kept per block too: an edit rebuilds the runs of the block it changed, and
//! every other block's runs are reused, moved to where the block now sits.
//!
//! [`BlockTextArea`]: koru_ui::text_field::BlockTextArea

use accesskit::{Node, NodeId, Role, TextPosition, TextSelection, TreeId, TreeUpdate};
use koru_draw::{geometry::Rect, theme::Brush};
use koru_editor::accessibility::geometry;
use koru_ui::text_field::LaidBlock;
use koru_workspace_host::accessibility::{Runs, Scope, TextBody};
use parley::{Cursor, LayoutAccessibility};
use std::collections::HashMap;

/// One block's runs, in its own coordinates, and the map back to its text.
struct Shaped {
    access: LayoutAccessibility,
    runs: Vec<(NodeId, Node)>,
}

/// A caret as the editor reports it: its block's id and its cursor there.
pub(super) type BlockCursor = (u64, Cursor);

/// What a publication was made from: owner, layout revision, where the
/// blocks sit, the text's origin and the viewport.
type Stamp = (NodeId, u64, u64, (f32, f32), Rect);

#[derive(Default)]
pub(super) struct TextAccess {
    owner: Option<NodeId>,
    blocks: HashMap<u64, Shaped>,
    minted: u64,
    shaped: Option<u64>,
    published: Option<Stamp>,
}

impl TextAccess {
    /// Call when the pane leaves the published tree (including a modal).
    pub fn forget_published(&mut self) {
        self.published = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn project(
        &mut self,
        base: NodeId,
        revision: u64,
        blocks: &[LaidBlock<'_>],
        selection: Option<(BlockCursor, BlockCursor)>,
        origin: (f32, f32),
        viewport: Rect,
        focused: bool,
        scope: Scope,
    ) -> TextBody {
        if self.owner != Some(base) {
            self.owner = Some(base);
            self.blocks.clear();
            self.minted = 0;
            self.published = None;
        }
        self.blocks
            .retain(|id, _| blocks.iter().any(|block| block.id == *id));
        for block in blocks {
            if !self.blocks.contains_key(&block.id) {
                let shaped = self.shape(base, block);
                self.blocks.insert(block.id, shaped);
            }
        }
        self.shaped = Some(revision);
        // Where every block sits, so moving one republishes the runs.
        let placement = blocks
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, block| {
                (hash ^ block.id ^ (u64::from(block.top.to_bits()) << 1))
                    .wrapping_mul(0x100_0000_01b3)
            });
        let stamp = (base, revision, placement, origin, viewport);
        let runs = if scope == Scope::Delta && self.published == Some(stamp) {
            Runs::Retained(
                blocks
                    .iter()
                    .flat_map(|block| self.blocks[&block.id].runs.iter().map(|(id, _)| *id))
                    .collect(),
            )
        } else {
            let mut all = Vec::new();
            for block in blocks {
                let mut runs = self.blocks[&block.id].runs.clone();
                geometry::translate(&mut runs, origin.0, origin.1 + block.top);
                all.extend(runs);
            }
            // Preserve complete text and reading order; do not advertise
            // offscreen glyph rectangles as places a client can hit-test.
            for (_, node) in &mut all {
                if node.bounds().is_some_and(|r| {
                    r.y1 < f64::from(viewport.y) || r.y0 > f64::from(viewport.y + viewport.h)
                }) {
                    node.clear_bounds();
                }
            }
            Runs::Published(all)
        };
        self.published = Some(stamp);
        let selection = focused
            .then(|| {
                let (anchor, focus) = selection?;
                Some(TextSelection {
                    anchor: self.position(blocks, anchor)?,
                    focus: self.position(blocks, focus)?,
                })
            })
            .flatten();
        TextBody {
            runs,
            selection,
            read_only: false,
        }
    }

    fn shape(&mut self, base: NodeId, block: &LaidBlock<'_>) -> Shaped {
        let mut access = LayoutAccessibility::default();
        let mut update = TreeUpdate {
            nodes: Vec::new(),
            tree: None,
            tree_id: TreeId::ROOT,
            focus: base,
        };
        let mut parent = Node::new(Role::MultilineTextInput);
        let minted = &mut self.minted;
        access.build_nodes(
            block.text,
            block.layout,
            &mut update,
            &mut parent,
            || {
                *minted += 1;
                // Same per-owner namespace scheme as native document runs.
                let id = base.0 ^ minted.wrapping_mul(0x9E37_79B9_7F4A_7C15);
                NodeId(if id == 0 { 1 } else { id })
            },
            0.0,
            0.0,
            |_node: &mut Node, _style: &parley::Style<Brush>| {},
        );
        if let Some((_, last)) = update.nodes.last_mut() {
            append_separator(last, block.separator);
        }
        Shaped {
            access,
            runs: update.nodes,
        }
    }

    fn position(
        &self,
        blocks: &[LaidBlock<'_>],
        (id, cursor): BlockCursor,
    ) -> Option<TextPosition> {
        let block = blocks.iter().find(|block| block.id == id)?;
        cursor.to_access_position(block.layout, &self.blocks.get(&id)?.access)
    }

    /// Reject a request against a stale layout rather than selecting different
    /// bytes after an edit. The owner then uses the editor's selection API.
    pub fn selection_bytes(
        &self,
        revision: u64,
        blocks: &[LaidBlock<'_>],
        selection: &TextSelection,
    ) -> Option<(usize, usize)> {
        if self.shaped != Some(revision) {
            return None;
        }
        let byte = |position: &TextPosition| {
            blocks.iter().find_map(|block| {
                let shaped = self.blocks.get(&block.id)?;
                let cursor = Cursor::from_access_position(position, block.layout, &shaped.access)?;
                Some(block.start + cursor.index())
            })
        };
        Some((byte(&selection.anchor)?, byte(&selection.focus)?))
    }
}

/// End a block's last run with the separator its layout leaves out, so the
/// text a reader gets has every line break the file has.
fn append_separator(run: &mut Node, separator: &str) {
    if separator.is_empty() {
        return;
    }
    let mut value = run.value().unwrap_or_default().to_owned();
    value.push_str(separator);
    run.set_value(value);
    let mut lengths = run.character_lengths().to_vec();
    lengths.push(separator.len() as u8);
    run.set_character_lengths(lengths);
    let widths = run.character_widths().map(<[f32]>::to_vec);
    if let Some(positions) = run.character_positions() {
        let end = positions.last().copied().unwrap_or(0.0)
            + widths
                .as_ref()
                .and_then(|w| w.last().copied())
                .unwrap_or(0.0);
        let mut positions = positions.to_vec();
        positions.push(end);
        run.set_character_positions(positions);
    }
    if let Some(mut widths) = widths {
        widths.push(0.0);
        run.set_character_widths(widths);
    }
    // Word starts index characters; a trailing separator starts no word.
}
