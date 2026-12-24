// SPDX-License-Identifier: MPL-2.0

//! Opt-in production-font probe for the file-pane's actual AccessKit adapter.
//! Run with `cargo run -p koru --example notepad_access_probe`; never a disk unit test.

#[path = "../src/notepad_view/text_access.rs"]
mod text_access;

use accesskit::NodeId;
use koru_draw::{geometry::Rect, text::TextEngine, theme};
use koru_ui::text_field::BlockTextArea;
use koru_workspace_host::accessibility::{Runs, Scope};
use vello::{Scene, kurbo::Affine};

fn laid_out(area: &mut BlockTextArea, engine: &mut TextEngine, viewport: Rect) {
    let mut scene = Scene::new();
    area.draw(&mut scene, Affine::IDENTITY, engine, viewport, None, true);
    while area.layout_pending() {
        area.draw(&mut scene, Affine::IDENTITY, engine, viewport, None, true);
    }
}

fn main() {
    let mut engine = TextEngine::new();
    let mut area = BlockTextArea::new(&mut engine, theme::role::body());
    let raw = "first\r\nsecond\rthird\nfourth\u{2028}last";
    area.set_text(&mut engine, raw);
    area.select_byte_range(&mut engine, 7, 13);
    let viewport = Rect::new(40.0, 70.0, 400.0, 48.0);
    laid_out(&mut area, &mut engine, viewport);
    assert_eq!(area.visible_text(), raw);
    let origin = area.layout_origin(viewport);
    let selection = |area: &BlockTextArea| {
        let (anchor, focus) = area.selection();
        area.block_cursor(anchor, false)
            .zip(area.block_cursor(focus, false))
    };
    let mut access = text_access::TextAccess::default();
    let blocks = area.laid_blocks();
    let whole = access.project(
        NodeId(99),
        1,
        &blocks,
        selection(&area),
        origin,
        viewport,
        true,
        Scope::Whole,
    );
    let Runs::Published(runs) = whole.runs else {
        panic!("whole projection needs runs")
    };
    assert!(
        !runs.is_empty(),
        "production font layout must expose text runs"
    );
    let concatenated = runs
        .iter()
        .filter_map(|(_, node)| node.value())
        .collect::<String>();
    assert_eq!(
        concatenated, raw,
        "AccessKit text preserves every separator"
    );
    let selected = whole.selection.unwrap();
    assert_eq!(access.selection_bytes(1, &blocks, &selected), Some((7, 13)));
    assert_eq!(
        access.selection_bytes(2, &blocks, &selected),
        None,
        "stale layout is refused"
    );
    let delta = access.project(
        NodeId(99),
        1,
        &blocks,
        selection(&area),
        origin,
        viewport,
        true,
        Scope::Delta,
    );
    let Runs::Retained(ids) = delta.runs else {
        panic!("caret-only publication reuses runs")
    };
    assert_eq!(ids, runs.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    access.forget_published();
    let restored = access.project(
        NodeId(99),
        1,
        &blocks,
        selection(&area),
        origin,
        viewport,
        true,
        Scope::Delta,
    );
    assert!(
        matches!(restored.runs, Runs::Published(_)),
        "closing a modal restores all text children"
    );
    assert!(
        runs.iter().any(|(_, node)| node.bounds().is_none()),
        "offscreen run bounds are withheld"
    );

    // A file of many blocks reads as one text, every line break included.
    let long: String = (0..3_000).map(|i| format!("line {i}\r\n")).collect();
    area.set_text(&mut engine, &long);
    laid_out(&mut area, &mut engine, viewport);
    let blocks = area.laid_blocks();
    assert!(blocks.len() > 2, "the text spans blocks");
    let mut access = text_access::TextAccess::default();
    let whole = access.project(
        NodeId(7),
        1,
        &blocks,
        selection(&area),
        origin,
        viewport,
        true,
        Scope::Whole,
    );
    let Runs::Published(runs) = whole.runs else {
        panic!("whole projection needs runs")
    };
    let concatenated = runs
        .iter()
        .filter_map(|(_, node)| node.value())
        .collect::<String>();
    assert_eq!(concatenated, long, "block separators are in the text");
    println!(
        "production-font file accessibility: raw separators, selection, cached runs, stale selection, modal restore, clipping and multi-block text passed"
    );
}
