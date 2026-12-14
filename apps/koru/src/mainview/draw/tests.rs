// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_draw::inspect;

#[test]
fn empty_context_follows_metrics_and_disappears_on_return_to_the_document() {
    let (mut view, workspace) = crate::mainview::harness::on_document();
    let document = koru_core::DocumentId::new();
    view.tabs_mut().active_mut().document = Some(document);
    view.active_document = Some(document);
    let index = view.tabs().active();
    view.context.set_immediately(true);
    view.relayout();
    let message = |view: &mut MainView| {
        let root = Affine::IDENTITY;
        let frame = inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 1200.0, 700.0));
        view.draw_frame(
            &mut Scene::new(),
            &workspace,
            &ImageCache::new(),
            root,
            false,
            (-1.0, -1.0),
        );
        frame
            .finish()
            .records
            .into_iter()
            .find(|r| r.name == "Context message")
    };
    assert!(message(&mut view).is_none());
    assert!(view.open_metrics(koru_ai_core::bots::MetricsScope::Workspace));
    let notice = message(&mut view).expect("Metrics has no context");
    let pane = view.context_rect();
    let bounds = notice.visible();
    assert!(bounds.width() > 0.0 && bounds.height() > 0.0);
    assert!(bounds.x0 >= pane.x as f64 && bounds.x1 <= (pane.x + pane.w) as f64);
    view.tabs_mut().select(index);
    assert!(message(&mut view).is_none());
    assert!(view.context.is_open());
}

#[test]
fn setup_background_draws_the_workspace_without_content_or_commands() {
    let mut view = MainView::new_for_setup();
    assert!(!view.entity_search.has_reader());
    assert!(view.help_headlines_rx.is_none());
    let mut scene = Scene::new();
    let capture = inspect::Frame::begin(1, Affine::IDENTITY, scene::rect(0.0, 0.0, 1000.0, 680.0));
    view.draw_profile_setup_background(&mut scene, Affine::IDENTITY, (1000.0, 680.0), false);
    let records = capture.finish().records;
    for name in ["HeaderRow", "Explore sidebar", "Content pane"] {
        assert!(
            records.iter().any(|record| record.name == name),
            "missing {name}"
        );
    }
    assert!(view.current_workspace().is_none());
    assert!(view.active_document.is_none());
    let layouts = view.relayouts;
    view.draw_profile_setup_background(&mut scene, Affine::IDENTITY, (1000.0, 680.0), false);
    assert_eq!(
        view.relayouts, layouts,
        "caret redraws must not relayout the workspace"
    );
}

/// Both embedded chat hosts receive the window's resolved document recents.
/// The composer uses this list for its plus menu; a document missing from the
/// Store listing is never offered even if an old recent id still names it.
#[test]
fn chat_tab_and_ai_pane_receive_the_same_resolved_document_recents() {
    let (mut view, workspace) = crate::mainview::harness::on_document();
    let document = koru_core::DocumentId::new();
    let stale = koru_core::DocumentId::new();
    View::set_entries(
        &mut view,
        vec![koru_core::explore::ExploreEntry {
            id: document,
            parent: None,
            ordinal: 0,
            title: "Saved context".into(),
            kind: koru_core::explore::KIND_DOCUMENT.into(),
            mime: None,
            note: None,
            trashed_at: None,
            trashed_by: None,
        }],
        None,
    );
    view.recents = vec![stale, document];
    let expected = vec![(
        koru_store_core::ids::DocumentId::from_uuid(document.as_uuid()),
        "Saved context".to_string(),
    )];
    let paint = |view: &mut MainView| {
        view.draw_frame(
            &mut Scene::new(),
            &workspace,
            &ImageCache::new(),
            Affine::IDENTITY,
            false,
            (-1.0, -1.0),
        );
    };

    assert!(view.open_ai_chat_tab());
    paint(&mut view);
    let TabView::AiChat(chat) = &mut view.tabs_mut().active_mut().view else {
        panic!("new chat tab is active");
    };
    assert!(!chat.set_recent_documents(expected.clone()));

    assert!(view.toggle_ai());
    paint(&mut view);
    assert!(!view.ai_chat.set_recent_documents(expected));
}

#[test]
fn resize_badge_hosts_preserve_sidebar_clamp_pane_center_and_small_pane_suppression() {
    let (mut view, _workspace) = crate::mainview::harness::on_document();
    view.sidebar_drag = Some(0.0);
    for width in [900.0, 350.0, 120.0] {
        view.viewport = (width, 600.0);
        let frame = inspect::Frame::begin(1, Affine::IDENTITY, scene::rect(0.0, 0.0, width, 600.0));
        view.draw_sidebar_width(&mut Scene::new(), Affine::IDENTITY);
        let snapshot = frame.finish();
        let badge = snapshot
            .records
            .iter()
            .find(|r| r.name == "KoruMeasurementBadge")
            .unwrap()
            .rect();
        let label = view.engine.simple_layout_in(
            &format!("{:.0}px", view.sidebar.full()),
            theme::role::hint(),
            theme::code_stack(),
        );
        let tw = label.width() + 14.0;
        let edge = view.sidebar_rect();
        assert_eq!(
            badge.x0,
            (edge.x + edge.w + 8.0).min((width - tw - 4.0).max(4.0)) as f64
        );
        assert_eq!(badge.y0, (theme::CAPTION_H + 12.0) as f64);
        // The painted rectangle adds the f32 origin before capture widens to f64.
        assert!((badge.width() - tw as f64).abs() < 0.001);
    }
    for pane in [
        Rect::new(30.0, 40.0, 480.0, 360.0),
        Rect::new(30.0, 40.0, 120.0, 80.0),
        Rect::new(30.0, 40.0, 119.0, 80.0),
        Rect::new(30.0, 40.0, 120.0, 79.0),
    ] {
        let frame = inspect::Frame::begin(1, Affine::IDENTITY, scene::rect(0.0, 0.0, 900.0, 600.0));
        view.draw_pane_size(&mut Scene::new(), Affine::IDENTITY, pane);
        let snapshot = frame.finish();
        let badge = snapshot
            .records
            .iter()
            .find(|r| r.name == "KoruMeasurementBadge");
        if pane.w < 120.0 || pane.h < 80.0 {
            assert!(badge.is_none());
        } else {
            let badge = badge.unwrap().rect();
            assert!((badge.center().x - pane.centre().0 as f64).abs() < 0.001);
            assert!((badge.center().y - pane.centre().1 as f64).abs() < 0.001);
        }
    }
    view.sidebar_drag = None;
    let frame = inspect::Frame::begin(1, Affine::IDENTITY, scene::rect(0.0, 0.0, 900.0, 600.0));
    view.draw_sidebar_width(&mut Scene::new(), Affine::IDENTITY);
    assert!(
        frame.finish().records.is_empty(),
        "drag lifetime stays host-owned"
    );
}

/// The band's fill, the tab strip and the caption's furniture are one row, so
/// the inspector shows them as children of a single HeaderRow — never as
/// loose records beside the sidebar, which stays a sibling.
#[test]
fn the_header_row_parents_the_strip_and_the_caption_furniture() {
    fn inside(records: &[inspect::Record], ancestor: usize, at: usize) -> bool {
        let mut parent = records[at].parent;
        while let Some(p) = parent {
            if p == ancestor {
                return true;
            }
            parent = records[p].parent;
        }
        false
    }

    let (mut view, workspace) = crate::mainview::harness::on_document();
    view.viewport = (1200.0, 700.0);
    let mut scene_out = Scene::new();
    let root = Affine::IDENTITY;
    let frame = inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 1200.0, 700.0));
    view.draw_frame(
        &mut scene_out,
        &workspace,
        &ImageCache::new(),
        root,
        false,
        (-1.0, -1.0),
    );
    let records = frame.finish().records;
    let header = records
        .iter()
        .position(|r| r.name == "HeaderRow")
        .expect("the header row is captured");
    assert_eq!(
        records.iter().filter(|r| r.name == "HeaderRow").count(),
        1,
        "one row, one node"
    );
    let band = records[header].rect();
    let cap = view.drawn_caption();
    assert_eq!(
        (band.x0, band.y0, band.x1, band.y1),
        (
            cap.x as f64,
            cap.y as f64,
            (cap.x + cap.w) as f64,
            (cap.y + cap.h) as f64
        ),
        "the node bounds the drawn caption band"
    );
    for (i, record) in records.iter().enumerate() {
        if matches!(
            record.name,
            "Tab strip" | "KoruButtonGroup" | "KoruBranchChip"
        ) {
            assert!(
                inside(&records, header, i),
                "{} escapes the HeaderRow",
                record.name
            );
        }
        if record.name == "Explore sidebar" {
            assert!(
                !inside(&records, header, i),
                "the sidebar is the HeaderRow's sibling, not its child"
            );
        }
        if record.name == "KoruRail"
            && let Some(sidebar) = records.iter().position(|r| r.name == "Explore sidebar")
        {
            assert!(
                !inside(&records, sidebar, i),
                "the rail is the sidebar's sibling, not its child (E75)"
            );
        }
        if record.name == "KoruIconButton" {
            let panes: Vec<usize> = records
                .iter()
                .enumerate()
                .filter_map(|(p, r)| (r.name == "Content pane").then_some(p))
                .collect();
            // The explore column's `…` buttons are icon buttons too (E76).
            let sidebar = records.iter().position(|r| r.name == "Explore sidebar");
            let lane = records.iter().position(|r| r.name == "KoruLane");
            assert!(
                inside(&records, header, i)
                    || panes.iter().any(|&p| inside(&records, p, i))
                    || sidebar.is_some_and(|s| inside(&records, s, i))
                    || lane.is_some_and(|s| inside(&records, s, i)),
                "a KoruIconButton answers to neither the HeaderRow, a Content pane nor the sidebar"
            );
        }
    }
    // The document's own AI and Context actions are the point of the rule:
    // they are in the capture, and they are inside the pane.
    let panes: Vec<usize> = records
        .iter()
        .enumerate()
        .filter_map(|(p, r)| (r.name == "Content pane").then_some(p))
        .collect();
    assert!(
        records.iter().enumerate().any(|(i, r)| {
            r.name == "KoruIconButton" && panes.iter().any(|&p| inside(&records, p, i))
        }),
        "the page's AI/Context buttons draw inside the Content pane"
    );
}

/// **No rule between the Koru mark and the first app** (2026-11-03, the
/// user's screenshot). The rail's ground and the lane's are one colour, and
/// they used to be two rects meeting at the lane's foot: at a display scale
/// where that edge falls between device pixels both fills antialiased the
/// row and the clear colour showed through as a short line across the rail.
/// The rail's ground now runs up under the lane, so in the rail's column no
/// fill has an edge at the lane's foot — and the first square has not moved.
#[test]
fn the_rail_ground_runs_under_the_lane_so_no_seam_shows_under_the_mark() {
    let (mut view, workspace) = crate::mainview::harness::on_document();
    view.viewport = (1200.0, 700.0);
    view.show_navigator(crate::panes::explore::NavigatorMode::Documents);
    view.toggle_sidebar();
    view.sidebar
        .advance(std::time::Instant::now() + std::time::Duration::from_secs(5));
    view.relayout();
    let root = Affine::IDENTITY;
    let frame = inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 1200.0, 700.0));
    view.draw_frame(
        &mut Scene::new(),
        &workspace,
        &ImageCache::new(),
        root,
        false,
        (-1.0, -1.0),
    );
    let records = frame.finish().records;
    let rail = records
        .iter()
        .position(|r| r.name == "KoruRail")
        .expect("the rail is drawn");
    let band = records[rail].rect();
    let lane = records
        .iter()
        .find(|r| r.name == "KoruLane")
        .expect("the lane is drawn")
        .rect();
    assert_eq!(band.y0, lane.y1, "the rail starts at the lane's foot");
    let (ground_at, ground) = records
        .iter()
        .enumerate()
        .find(|(_, r)| r.name == "fill" && r.parent == Some(rail))
        .map(|(i, r)| (i, r.rect()))
        .expect("the rail's ground");
    // One opaque fill across the lane's foot, drawn before the lane: the
    // lane's own edge then lands on its own colour, and nothing shows.
    assert!(
        ground.y0 <= lane.y0 && ground.y1 >= band.y1,
        "the ground runs from under the lane to the rail's foot: {ground:?}"
    );
    let lane_at = records.iter().position(|r| r.name == "KoruLane").unwrap();
    assert!(ground_at < lane_at, "the ground is under the lane");
    // The spacing is the rail's own: the first square where it always was.
    let squares = view.explore.apps_rail_rects(view.rail_area()).workspaces;
    assert_eq!(
        squares[0].1.y as f64,
        band.y0 + crate::panes::sidebar::apps_rail::PAD_TOP as f64
    );
}

/// Both the docked explorer pane and the document pane wear a top-left rounded
/// corner beneath the header's continuous top hairline: the explorer is a white
/// pane masked against the rail/header ground, and the document's corner beside
/// it is masked in the explorer pane with the header hairline running across it.
#[test]
fn the_docked_explorer_and_document_keep_curved_top_left_corners_and_top_line() {
    let (mut view, workspace) = crate::mainview::harness::on_document();
    view.viewport = (1200.0, 700.0);
    view.show_navigator(crate::panes::explore::NavigatorMode::Documents);
    view.toggle_sidebar();
    view.sidebar
        .advance(std::time::Instant::now() + std::time::Duration::from_secs(5));
    view.relayout();
    let root = Affine::IDENTITY;
    let frame = inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 1200.0, 700.0));
    view.draw_frame(
        &mut Scene::new(),
        &workspace,
        &ImageCache::new(),
        root,
        false,
        (-1.0, -1.0),
    );
    let records = frame.finish().records;
    let colour = |i: usize| {
        records[i]
            .properties
            .iter()
            .find(|p| p.name == "color")
            .map(|p| p.value.clone())
            .expect("a fill records its colour")
    };
    let fills_of = |parent: usize| {
        records
            .iter()
            .enumerate()
            .filter(move |(_, r)| r.name == "fill" && r.parent == Some(parent))
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    };
    let sb = view.sidebar_rect();
    let pane = MainView::pane_of(sb);
    let top = view.content().y - 0.5;
    let pane_fill = inspect::color(crate::panes::explore::pane_fill());
    let ground = inspect::color(theme::base_fill());
    let border = inspect::color(theme::p().panel_border);
    assert_ne!(
        pane_fill, ground,
        "the docked explorer uses pane_bg rather than the rail ground"
    );
    let corners: Vec<_> = records.iter().filter(|r| r.name == "CardCorner").collect();
    assert_eq!(
        corners.len(),
        4,
        "only the four outer corners of the unified explorer+document frame are rounded"
    );
    assert!(
        corners
            .iter()
            .all(|r| (r.rect().x0 - (view.drawn_caption().x - 0.5) as f64).abs() > 1.0),
        "the explorer/document interior seam stays straight at top and bottom"
    );

    // The lane draws the explorer's top hairline across the pane, one
    // short vertical divider aligned to the explorer/document pane seam, and
    // no full-height vertical divider cutting through the header.
    let lane = records
        .iter()
        .rposition(|r| r.name == "KoruLane")
        .expect("the window lane is drawn");
    let lane_fills = fills_of(lane);
    let expected_top = scene::rect(pane.x, top, pane.w.max(0.0), 0.5);
    assert!(
        lane_fills
            .iter()
            .any(|&i| records[i].rect() == expected_top && colour(i) == border),
        "the lane draws the explorer's top hairline"
    );
    let short_dividers: Vec<_> = lane_fills
        .iter()
        .filter_map(|&i| {
            let rect = records[i].rect();
            (rect.width() <= 1.0 && (rect.height() - (theme::CAPTION_H as f64 - 24.0)).abs() < 0.5)
                .then_some(rect)
        })
        .collect();
    assert_eq!(
        short_dividers.len(),
        1,
        "only the trailing vertical divider before the tabs is drawn"
    );
    assert_eq!(
        short_dividers[0].x0,
        (sb.x + sb.w - 0.5) as f64,
        "the divider aligns with the explorer/document pane border"
    );
    assert!(
        !lane_fills.iter().any(|&i| {
            let rect = records[i].rect();
            rect.width() <= 1.0 && rect.height() >= theme::CAPTION_H as f64 * 0.75
        }),
        "no full-height vertical divider cuts through the header ground"
    );
}

#[test]
fn collapsed_sidebar_hides_the_rail_and_rounds_all_four_document_corners() {
    let (mut view, workspace) = crate::mainview::harness::on_document();
    view.viewport = (1200.0, 700.0);
    view.sidebar.set_immediately(false);
    view.relayout();
    let root = Affine::IDENTITY;
    let frame = inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 1200.0, 700.0));
    view.draw_frame(
        &mut Scene::new(),
        &workspace,
        &ImageCache::new(),
        root,
        false,
        (-1.0, -1.0),
    );
    let records = frame.finish().records;
    assert!(
        !records.iter().any(|r| r.name == "KoruRail"),
        "collapsed sidebar hides the app rail"
    );
    assert!(
        !records.iter().any(|r| r.name == "KoruLane"),
        "collapsed sidebar folds controls into the caption"
    );
    let corners: Vec<_> = records.iter().filter(|r| r.name == "CardCorner").collect();
    assert_eq!(
        corners.len(),
        4,
        "all four corners of the collapsed document card are rounded"
    );
}

#[test]
fn floating_outline_stays_on_one_device_pixel_at_fractional_scales() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let root = Affine::translate((0.3, 0.7)) * Affine::scale(scale);
        let outline = preview_outline(root, Rect::new(46.0, 46.0, 270.0, 600.0));
        let bounds = outline.rect();
        for edge in [bounds.x0, bounds.y0, bounds.x1, bounds.y1] {
            assert_eq!((edge - 0.5).fract(), 0.0);
            assert_eq!((edge + 0.5).fract(), 0.0);
        }
    }
}

/// **The navigator's Trash row is drawn, hit and published alike in every
/// mode that lists it** (the third window run of Bots: in Chats and Bots it
/// was published — UI Automation's Invoke opened the Trash — but nothing was
/// drawn and a click did nothing, because those modes' own surfaces were
/// handed the whole column and the column drew and hit its pinned rows only
/// where the library rows stood). For each mode this build shows, through
/// the window: the row is in the painted frame at the column's foot and not
/// clipped, a click at its centre (`View::mouse_down`) opens the Trash, and
/// its published bounds are its drawn bounds.
#[test]
fn the_trash_row_is_drawn_clicked_and_published_alike_in_every_mode() {
    use crate::panes::explore::NavigatorMode;
    use koru_workspace_host::accessibility::{Scope, SemanticNode, ViewSlot};
    fn flatten(nodes: &[SemanticNode], out: &mut Vec<SemanticNode>) {
        for node in nodes {
            out.push(node.clone());
            flatten(&node.children, out);
        }
    }

    let (mut view, mut workspace) = crate::mainview::harness::on_document();
    view.set_viewport(940.0, 620.0);
    let page = crate::mainview::harness::a_document(&mut workspace.ws, "In front");
    let trash = koru_i18n::t(crate::format::lang(), koru_i18n::Key::WorkspacesTrash);
    // Bots moved Trash into the Bots header menu (3ce72f9cf), so only the
    // non-Socials, non-Bots explorer modes keep a footer Trash row.
    let modes: Vec<NavigatorMode> = NavigatorMode::ALL
        .into_iter()
        .filter(|mode| {
            mode.shown_in_product()
                && !matches!(*mode, NavigatorMode::Socials | NavigatorMode::Bots)
        })
        .collect();
    assert!(modes.contains(&NavigatorMode::Chats));
    for mode in modes {
        view.open_node(&workspace.ws, page);
        // Switching apps keeps a collapsed explorer collapsed (main,
        // 9e91c3632): the docked column is opened for what is checked here.
        view.sidebar.set_immediately(true);
        view.show_navigator(mode);
        view.sidebar
            .advance(std::time::Instant::now() + std::time::Duration::from_secs(5));
        view.relayout();
        assert_eq!(view.explore.navigator_mode(), mode);

        let root = Affine::IDENTITY;
        let frame = inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 940.0, 620.0));
        view.draw_frame(
            &mut Scene::new(),
            &workspace,
            &ImageCache::new(),
            root,
            false,
            (-1.0, -1.0),
        );
        let records = frame.finish().records;
        let drawn = records
            .iter()
            .find(|r| {
                r.name == "ExploreRow"
                    && r.properties
                        .iter()
                        .any(|p| p.name == "row" && p.value == "Trash")
            })
            .unwrap_or_else(|| panic!("{mode:?}: the Trash row is painted"));
        let rect = drawn.rect();
        assert_eq!(drawn.visible(), rect, "{mode:?}: inside the column's clip");
        let column = records
            .iter()
            .find(|r| r.name == "Explore sidebar")
            .expect("the column is drawn")
            .rect();
        assert!(
            rect.x0 >= column.x0
                && rect.x1 <= column.x1
                && rect.y1 <= column.y1
                && column.y1 - rect.y1 < 2.0 * theme::NAV_ROW_H as f64,
            "{mode:?}: at the column's foot: {rect:?} in {column:?}"
        );

        let mut published = Vec::new();
        flatten(
            &view.semantics(ViewSlot::from_raw(1), Scope::Whole),
            &mut published,
        );
        let node = published
            .iter()
            .find(|n| n.role == accesskit::Role::Button && n.label.as_deref() == Some(trash))
            .unwrap_or_else(|| panic!("{mode:?}: the Trash row is published"));
        let bounds = node.bounds.expect("with bounds");
        assert_eq!(
            scene::rect(bounds.x, bounds.y, bounds.w, bounds.h),
            rect,
            "{mode:?}: published where it is drawn"
        );

        let (x, y) = (
            (rect.x0 + rect.x1) as f32 * 0.5,
            (rect.y0 + rect.y1) as f32 * 0.5,
        );
        View::mouse_down(&mut view, &mut workspace.ws, x, y, false);
        View::mouse_up(&mut view, &mut workspace.ws);
        assert!(
            matches!(view.tabs().active_tab().view, TabView::Trash(_)),
            "{mode:?}: a click on the row opens the Trash"
        );
    }
}
