// SPDX-License-Identifier: MPL-2.0

//! Document layout under display density: `Compact` tightens vertical spacing
//! and leading across a `TextScale::Follow` document while leaving configured
//! font sizes and glyph-scaled horizontal geometry untouched.
//!
//! Lives in its own integration test target so mutating the process-global
//! `theme::density()` / `theme::doc_text_size()` never races with parallel unit
//! tests inside `koru-editor`.

use std::sync::Mutex;
use std::time::Instant;

use koru_core::node::Node;
use koru_core::schema::{Parent, WorkspaceDoc};
use koru_core::{Heading, WorkspaceId};
use koru_draw::text::TextEngine;
use koru_draw::theme::{self, Density};
use koru_editor::body::{Body, TextScale};
use koru_editor::pending_image::{self, Place};
use koru_editor::rowlayout;

static THEME_LOCK: Mutex<()> = Mutex::new(());

struct RestoreTheme {
    density: Density,
    doc_px: Option<u8>,
}

impl RestoreTheme {
    fn capture() -> Self {
        Self {
            density: theme::density(),
            doc_px: theme::chosen_doc_text_size(),
        }
    }
}

impl Drop for RestoreTheme {
    fn drop(&mut self) {
        theme::set_density(self.density);
        theme::set_doc_text_size(self.doc_px);
    }
}

fn reflow_all(engine: &mut TextEngine, body: &mut Body) {
    rowlayout::reflow(engine, body, 900.0, 0.0, 0.0, f32::INFINITY, 1.0);
}

fn sample_document() -> (WorkspaceDoc, Body) {
    let mut ws = WorkspaceDoc::create(WorkspaceId::new(), "t").unwrap();
    let doc = ws
        .insert(Parent::Root, Node::document("Spec").unwrap())
        .unwrap();
    let h1 = ws
        .insert(Parent::Node(doc), Node::paragraph("Overview").unwrap())
        .unwrap();
    ws.set_heading(h1, Some(Heading::H1)).unwrap();
    ws.insert(
        Parent::Node(doc),
        Node::paragraph("First paragraph of prose.").unwrap(),
    )
    .unwrap();
    ws.insert(
        Parent::Node(doc),
        Node::paragraph("Second paragraph of prose.").unwrap(),
    )
    .unwrap();
    let h2 = ws
        .insert(Parent::Node(doc), Node::paragraph("Details").unwrap())
        .unwrap();
    ws.set_heading(h2, Some(Heading::H2)).unwrap();
    ws.insert(Parent::Node(doc), Node::task("Check spacing").unwrap())
        .unwrap();
    ws.insert(
        Parent::Node(doc),
        Node::code("let density = Compact;").unwrap(),
    )
    .unwrap();

    let mut body = Body::empty_over(&ws);
    body.root = Some(doc);
    body.flat = true;
    body.title_row = true;
    body.text_scale = TextScale::Follow;
    body.rebuild(&ws);
    (ws, body)
}

#[test]
fn compact_density_tightens_document_vertical_spacing_without_changing_font_sizes() {
    let _guard = THEME_LOCK.lock().unwrap();
    let _restore = RestoreTheme::capture();

    for configured_px in [None, Some(14_u8)] {
        theme::set_doc_text_size(configured_px);

        let (_ws, mut body) = sample_document();
        let mut engine = TextEngine::new();

        theme::set_density(Density::Normal);
        reflow_all(&mut engine, &mut body);
        let normal_sizes: Vec<f32> = body.rows.iter().map(|r| r.type_step().size).collect();
        let normal_text_x: Vec<f32> = body.rows.iter().map(|r| r.text_x()).collect();
        let normal_heights: Vec<f32> = body.rows.iter().map(|r| r.height).collect();
        let normal_ys: Vec<f32> = body.rows.iter().map(|r| r.y).collect();
        let normal_spaces: Vec<f32> = body.rows.iter().map(|r| r.space_above).collect();
        let normal_metrics = body.metrics();
        let normal_total = body.rows.last().map(|r| r.y + r.height).unwrap();

        theme::set_density(Density::Compact);
        reflow_all(&mut engine, &mut body);
        let compact_sizes: Vec<f32> = body.rows.iter().map(|r| r.type_step().size).collect();
        let compact_text_x: Vec<f32> = body.rows.iter().map(|r| r.text_x()).collect();
        let compact_heights: Vec<f32> = body.rows.iter().map(|r| r.height).collect();
        let compact_ys: Vec<f32> = body.rows.iter().map(|r| r.y).collect();
        let compact_spaces: Vec<f32> = body.rows.iter().map(|r| r.space_above).collect();
        let compact_metrics = body.metrics();
        let compact_total = body.rows.last().map(|r| r.y + r.height).unwrap();

        assert_eq!(
            compact_sizes, normal_sizes,
            "configured_px={configured_px:?}: Compact must keep every row's font size"
        );
        assert_eq!(
            compact_text_x, normal_text_x,
            "configured_px={configured_px:?}: Compact must keep horizontal text alignment"
        );
        for (i, (ch, nh)) in compact_heights.iter().zip(&normal_heights).enumerate() {
            assert!(
                ch < nh,
                "configured_px={configured_px:?} row {i}: expected tighter line height ({ch} < {nh})"
            );
        }
        // Heading rows (indices 1 and 4) keep tighter space_above.
        assert!(compact_spaces[1] < normal_spaces[1]);
        assert!(compact_spaces[4] < normal_spaces[4]);
        // Title gap, block pad, row gap, and total height all tighten.
        assert!(compact_metrics.title_gap < normal_metrics.title_gap);
        assert!(compact_metrics.code_pad < normal_metrics.code_pad);
        assert!(compact_metrics.row_gap < normal_metrics.row_gap);
        assert!(compact_total < normal_total);

        // Switching back to Normal restores exact positions and heights via sync_metrics().
        theme::set_density(Density::Normal);
        reflow_all(&mut engine, &mut body);
        let restored_ys: Vec<f32> = body.rows.iter().map(|r| r.y).collect();
        let restored_heights: Vec<f32> = body.rows.iter().map(|r| r.height).collect();
        assert_eq!(restored_ys, normal_ys);
        assert_eq!(restored_heights, normal_heights);

        // Legacy Comfortable density renders identically to Normal.
        theme::set_density(Density::Comfortable);
        reflow_all(&mut engine, &mut body);
        let comfortable_ys: Vec<f32> = body.rows.iter().map(|r| r.y).collect();
        let comfortable_heights: Vec<f32> = body.rows.iter().map(|r| r.height).collect();
        assert_eq!(comfortable_ys, normal_ys);
        assert_eq!(comfortable_heights, normal_heights);
        assert_eq!(compact_ys.len(), normal_ys.len());
    }
}

#[test]
fn pending_image_reservation_follows_compact_row_gap() {
    let _guard = THEME_LOCK.lock().unwrap();
    let _restore = RestoreTheme::capture();

    theme::set_doc_text_size(None);
    let (ws, mut body) = sample_document();
    let mut pending = Vec::new();
    pending_image::begin(
        &mut pending,
        &ws,
        &body,
        false,
        1,
        Place::End,
        Instant::now(),
    );

    theme::set_density(Density::Normal);
    pending_image::reserve(&mut body, &pending, 900.0, 1.0);
    let normal_height = body.reserved()[0].height;

    theme::set_density(Density::Compact);
    pending_image::reserve(&mut body, &pending, 900.0, 1.0);
    let compact_height = body.reserved()[0].height;

    assert!(
        compact_height < normal_height,
        "compact reservation ({compact_height}) should tighten with row_gap ({normal_height})"
    );
}
