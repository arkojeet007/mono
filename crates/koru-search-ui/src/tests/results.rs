// SPDX-License-Identifier: MPL-2.0

//! The results list.

use super::*;
use crate::elements::BODY_KEY;

#[test]
fn only_workspace_and_document_titles_use_the_compact_result() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let node = a_node_id();
    let mut result = hit(profile, workspace, &node);

    // **Tokens, not English labels.** The store ranks and stores these, and
    // a surface resolves whatever words it wants to show.
    result.field = field::TITLE.into();
    assert!(LauncherSurface::is_title_match(&result));
    result.field = field::WORKSPACE.into();
    assert!(LauncherSurface::is_title_match(&result));

    result.field = field::heading(1);
    assert!(!LauncherSurface::is_title_match(&result));
    result.field = field::BODY.into();
    assert!(!LauncherSurface::is_title_match(&result));
}

#[test]
fn result_context_does_not_repeat_the_matching_field() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let node = a_node_id();
    let mut result = hit(profile, workspace, &node);

    assert_eq!(row_text::context(&result), "Roadmap / Shortcuts");
    result.lifecycle = Lifecycle::Trashed;
    assert_eq!(row_text::context(&result), "Roadmap / Shortcuts · In Trash");
}

#[test]
fn a_row_says_its_place_without_its_own_title() {
    let mut result = hit(ProfileId::new(), WorkspaceId::new(), &a_node_id());
    let span = |start, end| koru_store_wire::search::MatchSpan { start, end };
    result.breadcrumb_spans = vec![span(0, 4), span(10, 19)];
    let (place, spans) = row_text::place(&result);
    assert_eq!(place, "Roadmap");
    assert_eq!(
        spans,
        vec![Span { start: 0, end: 4 }],
        "only what is left of it"
    );
    result.lifecycle = Lifecycle::Trashed;
    assert_eq!(row_text::place(&result).0, "Roadmap · In Trash");
    // A workspace is nowhere but in itself.
    result.lifecycle = Lifecycle::Live;
    result.breadcrumb = "Shortcuts".into();
    assert_eq!(row_text::place(&result).0, "Shortcuts");
}

#[test]
fn wheel_scrolls_only_the_results_between_fixed_header_and_footer() {
    let mut surface = ten_results();
    let body = surface.rect_of(BODY_KEY);
    assert_eq!(body.y, HEADER_H + 1.0);
    assert_eq!(body.y + body.h, 300.0 - FOOTER_H - 1.0);
    surface.scroll_by(MouseScrollDelta::LineDelta(0.0, -1.0));
    assert!(surface.scroll > 0.0);
    assert_eq!(surface.rect_of(BODY_KEY), body);
}

fn ten_results() -> LauncherSurface {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = vec![hit(profile, workspace, &a_node_id()); 10];
    surface.set_viewport(600.0, 300.0);
    surface
}

#[test]
fn footer_click_cannot_hit_a_clipped_result_row() {
    let mut surface = ten_results();
    assert!(!surface.mouse_down(350.0, 290.0, false));
    assert!(surface.take_target().is_none());
}
