// SPDX-License-Identifier: MPL-2.0

//! The page before anything is typed.

use super::*;
use crate::elements::BODY_KEY;
use crate::home::pin_parts;
use crate::view::Press;

#[test]
fn empty_opened_state_and_recent_searches_have_separate_lines() {
    let mut surface = LauncherSurface::new();
    surface.recent_queries = vec![RecentQuery {
        text: "what".into(),
        used_at_ms: 2,
    }];

    let frame = &surface.lay_out().frame;
    let note = frame.rect_of("Note").expect("what will be here, in words");
    let headings: Vec<_> = frame
        .named("Section heading")
        .map(|node| node.rect)
        .collect();
    let row = frame.rect_of("Launcher row").unwrap();
    assert_eq!(headings.len(), 2);
    assert!(headings[0].y + headings[0].h <= note.y);
    assert!(note.y + note.h <= headings[1].y);
    assert!(headings[1].y + headings[1].h <= row.y);
}

#[test]
fn arrows_navigate_recent_queries_when_no_opened_target_exists() {
    let mut surface = LauncherSurface::new();
    surface.pending_read = None;
    surface.pending_replace = None;
    surface.page.hits.clear();
    surface.recent_queries = vec![
        RecentQuery {
            text: "what".into(),
            used_at_ms: 2,
        },
        RecentQuery {
            text: "ideas".into(),
            used_at_ms: 1,
        },
    ];

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.current_stop(), Some(Stop::RecentQuery(0)));

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.current_stop(), Some(Stop::RecentQuery(1)));

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowUp),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.current_stop(), Some(Stop::RecentQuery(0)));
}

#[test]
fn enter_runs_the_selected_recent_query() {
    let mut surface = LauncherSurface::new();
    surface.pending_read = None;
    surface.pending_replace = None;
    surface.page.hits.clear();
    surface.recent_queries = vec![RecentQuery {
        text: "shortcuts".into(),
        used_at_ms: 1,
    }];

    surface.key(
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty(),
    );
    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty(),));

    assert_eq!(surface.query.value(), "shortcuts");
    assert!(!matches!(
        surface.current_stop(),
        Some(Stop::RecentQuery(_))
    ));
    assert!(surface.take_target().is_none());
}

#[test]
fn landing_arrows_cross_from_opened_targets_into_recent_queries() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.pending_read = None;
    surface.pending_replace = None;
    surface.page.hits = vec![hit(profile, workspace, &a_node_id())];
    surface.recent_queries = vec![RecentQuery {
        text: "shortcuts".into(),
        used_at_ms: 1,
    }];

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.current_stop(), Some(Stop::RecentQuery(0)));

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowUp),
        None,
        ModifiersState::empty(),
    ));
    assert!(!matches!(
        surface.current_stop(),
        Some(Stop::RecentQuery(_))
    ));
    assert_eq!(surface.selected_hit(), Some(0));
}

#[test]
fn landing_scroll_uses_three_opened_rows_and_recent_queries_as_one_extent() {
    let mut surface = a_full_landing();
    let body = surface.rect_of(BODY_KEY);

    assert_eq!(surface.landing_opened_count(), LANDING_OPENED_LIMIT);
    let rows = surface.lay_out().frame.named("Launcher row").count();
    assert_eq!(rows, LANDING_OPENED_LIMIT + RECENT_QUERY_LIMIT);
    let (_, before) = middle_of(&mut surface, Press::Stop(Stop::RecentQuery(0)));
    surface.scroll_by(MouseScrollDelta::LineDelta(0.0, -1.0));
    let (content, offset) = surface
        .lay_out()
        .frame
        .node(BODY_KEY)
        .unwrap()
        .scroll
        .unwrap();
    assert!(offset > 0.0 && offset == surface.scroll);
    let (_, after) = middle_of(&mut surface, Press::Stop(Stop::RecentQuery(0)));
    assert_eq!(before - after, offset, "both lists move together");
    assert_eq!(surface.scrollbar().unwrap().max_scroll, content - body.h);
}

/// Three rows opened lately and five searches, in a window too short for them.
fn a_full_landing() -> LauncherSurface {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.page.hits = (0..8)
        .map(|_| hit(profile, workspace, &a_node_id()))
        .collect();
    surface.recent_queries = (0..RECENT_QUERY_LIMIT)
        .map(|index| RecentQuery {
            text: format!("query {index}"),
            used_at_ms: index as i64,
        })
        .collect();
    surface.set_viewport(600.0, 260.0);
    surface
}

#[test]
fn pins_are_one_line_above_what_was_opened() {
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.set_pinned(&[
        ("Bugs".into(), DocumentId::new(), workspace, true),
        ("Ideas".into(), DocumentId::new(), workspace, false),
    ]);
    let frame = &surface.lay_out().frame;
    let pins: Vec<_> = frame.named("Pinned chip").map(|node| node.rect).collect();
    assert_eq!(pins.len(), 2);
    assert_eq!(pins[0].y, pins[1].y);
    assert!(pins[1].x > pins[0].x + pins[0].w);
    assert!(
        pins[0].w > pins[1].w,
        "one shows its title, one its icon alone"
    );
    let recent = frame.named("Section heading").nth(1).unwrap().rect;
    assert!(recent.y >= pins[0].y + pins[0].h);
    assert!(
        format!("{:?}", surface.semantics()).contains("Ideas"),
        "an icon alone still says its name"
    );
}

#[test]
fn pin_parts_treat_a_leading_emoji_as_the_icon() {
    assert_eq!(pin_parts("🐛 Bugs"), (Some("🐛"), "Bugs"));
    assert_eq!(pin_parts("Bugs"), (None, "Bugs"));
    assert_eq!(pin_parts("🔥"), (Some("🔥"), ""));
}

#[test]
fn landing_left_right_moves_among_pins_and_down_enters_recents() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    with_catalog(&mut surface, profile, workspace);
    surface.set_pinned(&[
        ("Bugs".into(), DocumentId::new(), workspace, false),
        ("Ideas".into(), DocumentId::new(), workspace, false),
    ]);
    surface.page.hits = vec![
        hit(profile, workspace, &a_node_id()),
        hit(profile, workspace, &a_node_id()),
    ];
    surface.pending_read = None;
    surface.pending_replace = None;

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowRight),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.current_stop(), Some(Stop::Pin(0)));

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowRight),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.current_stop(), Some(Stop::Pin(1)));

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowDown),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.selected_hit(), Some(0));

    assert!(surface.key(
        &Key::Named(NamedKey::ArrowUp),
        None,
        ModifiersState::empty(),
    ));
    assert_eq!(surface.current_stop(), Some(Stop::Pin(1)));
}

#[test]
fn landing_keyboard_navigation_scrolls_the_last_recent_query_into_view() {
    let mut surface = a_full_landing();
    for _ in 1..(LANDING_OPENED_LIMIT + RECENT_QUERY_LIMIT) {
        assert!(surface.move_selection(1));
    }

    let last = Stop::RecentQuery(RECENT_QUERY_LIMIT - 1);
    assert_eq!(surface.current_stop(), Some(last));
    surface.lay_out();
    let row = surface.rect_of(surface.key_of(Press::Stop(last)).unwrap());
    let body = surface.rect_of(BODY_KEY);
    assert!(row.y >= body.y);
    assert!(row.y + row.h <= body.y + body.h);
}

#[test]
fn workspace_landing_never_surfaces_global_query_history() {
    let surface =
        LauncherSurface::for_workspace(ProfileId::new(), WorkspaceId::new(), "Roadmap".into());
    assert!(!surface.shows_recent_queries());
    assert!(LauncherSurface::new().shows_recent_queries());
}

/// QUESTIONS #7 (maintainer 2026-10-10): with `ENABLE_CANVAS` off, a canvas the
/// store answered with never becomes a row the surface lists or opens.
#[test]
fn a_landing_page_drops_canvases_while_the_build_hides_them() {
    koru_features::testing::with(koru_features::Features::ALL_OFF, || {
        let (reader, response_tx, _request_rx) = SearchReader::test_pair();
        let profile = ProfileId::new();
        let workspace = WorkspaceId::new();
        let mut surface = LauncherSurface::new();
        surface.reader = Some(reader);
        with_catalog(&mut surface, profile, workspace);
        surface.pending_read = Some(3);
        let page_hit = hit(profile, workspace, &a_node_id());
        let mut canvas = hit(profile, workspace, &a_node_id());
        canvas.document_kind = "canvas".into();
        response_tx
            .send(SearchReadResponse {
                seq: 3,
                result: SearchReadResult::Page {
                    append: false,
                    result: Ok(SearchResponse {
                        page: SearchPage {
                            hits: vec![canvas, page_hit.clone()],
                            next_offset: None,
                            updating_workspaces: Vec::new(),
                            corrected_query: None,
                            reading: None,
                            request_seq: 3,
                        },
                        facets: None,
                        recent_queries: None,
                    }),
                },
            })
            .unwrap();
        assert!(surface.apply_ready_reads());
        assert_eq!(surface.page.hits, vec![page_hit]);
    });
}

// ------------------------------------------------------- the page in the app

/// Where the keyboard starts, and what `↵` there does.
#[test]
fn a_new_tab_starts_on_document_and_enter_opens_a_blank_one() {
    let mut surface = in_app(LauncherFrame::NewTab);
    assert_eq!(surface.view_mode(), ViewMode::Home);
    assert_eq!(surface.field_state(), SearchFieldState::Empty);
    assert_eq!(surface.current_stop(), Some(Stop::New(NewItem::Document)));
    press(&mut surface, NamedKey::Enter);
    assert_eq!(
        surface.take_action(),
        Some(LauncherAction::New {
            item: NewItem::Document,
            words: None,
            disposition: Disposition::CurrentWindow,
        })
    );
    assert_eq!(surface.take_action(), None, "taken once");
}

/// **The tiles read like a page**: left and right go through all six, up and
/// down keep the column, and the pins are the line above.
#[test]
fn the_arrows_walk_the_tiles_and_leave_them_at_both_ends() {
    let mut surface = in_app(LauncherFrame::Compact);
    surface.set_pinned(&[("Bugs".into(), DocumentId::new(), WorkspaceId::new(), true)]);
    surface.recents = Some(vec![a_recent(RecentKind::Chat, None, "Plans")]);
    for item in NewItem::ALL.into_iter().skip(1) {
        assert!(press(&mut surface, NamedKey::ArrowRight));
        assert_eq!(surface.current_stop(), Some(Stop::New(item)));
    }
    press(&mut surface, NamedKey::ArrowUp);
    assert_eq!(surface.current_stop(), Some(Stop::New(NewItem::Bot)));
    press(&mut surface, NamedKey::ArrowUp);
    assert_eq!(surface.current_stop(), Some(Stop::New(NewItem::Chat)));
    press(&mut surface, NamedKey::ArrowUp);
    assert_eq!(surface.current_stop(), Some(Stop::Pin(0)));
    for expected in [
        Stop::New(NewItem::Chat),
        Stop::New(NewItem::Bot),
        Stop::New(NewItem::AgentTerminal),
        Stop::Recent(0),
    ] {
        press(&mut surface, NamedKey::ArrowDown);
        assert_eq!(surface.current_stop(), Some(expected));
    }
}

/// **A build without a feature has no tile for it**, and no command and no
/// Create row either.
#[test]
fn features_turned_off_take_their_tiles_commands_and_rows_with_them() {
    koru_features::testing::with(koru_features::Features::ALL_OFF, || {
        let mut surface = in_app(LauncherFrame::NewTab);
        assert_eq!(surface.tiles(), vec![NewItem::Document, NewItem::Shell]);
        type_str(&mut surface, "new");
        assert_eq!(
            surface.trailing,
            vec![Offered::Command(Command::NewShell)],
            "no Bot, no agent's terminal, no canvas"
        );
        let rows = surface.create_rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].create,
            Create::Document {
                title: "new".into()
            }
        );
    });
}

/// Every chord starts its thing while the search box has the caret.
#[test]
fn the_chords_start_their_tiles() {
    for (letter, item) in [
        ("d", NewItem::Document),
        ("c", NewItem::Chat),
        ("t", NewItem::Task),
        ("b", NewItem::Bot),
        ("s", NewItem::Shell),
        ("a", NewItem::AgentTerminal),
    ] {
        let mut surface = in_app(LauncherFrame::Compact);
        assert!(chord(&mut surface, letter));
        assert_eq!(
            surface.take_action(),
            Some(LauncherAction::New {
                item,
                words: None,
                disposition: Disposition::CurrentWindow,
            })
        );
        assert!(surface.query.is_empty(), "{letter} was not typed");
    }
}

/// The Agent's overlay offers no tiles yet, so its keys stay as they are.
#[test]
fn a_surface_whose_host_offers_nothing_new_has_no_tiles_and_no_chords() {
    let mut surface = LauncherSurface::new();
    assert!(surface.tiles().is_empty());
    chord(&mut surface, "d");
    assert_eq!(surface.take_action(), None);
    set_query(&mut surface, "fix login");
    assert!(surface.create_rows().is_empty());
}

/// **Recent holds everything, newest first as it was given**, in this
/// workspace or in none, five at most, and names only what still has a name.
#[test]
fn recent_shows_five_of_this_workspace_with_their_kind() {
    let (profile, here, there) = (ProfileId::new(), WorkspaceId::new(), WorkspaceId::new());
    let mut surface = LauncherSurface::for_workspace(profile, here, "Roadmap".into());
    surface.host_in_app(LauncherFrame::NewTab);
    surface.set_host(Box::new(Names));
    let mut gone = a_recent(RecentKind::Settings, None, "");
    gone.title = None;
    gone.target_id = "unknown".into();
    let mut settings = gone.clone();
    settings.target_id = "appearance".into();
    let mut inbox = a_recent(RecentKind::TaskList, Some(here), "");
    inbox.title = None;
    inbox.target_id = "inbox".into();
    let mut shell = a_recent(RecentKind::Shell, Some(here), "PowerShell");
    shell.sub_id = Some("D:\\build".into());
    surface.recents = Some(vec![
        a_recent(RecentKind::Document, Some(there), "Elsewhere"),
        gone,
        settings,
        inbox,
        shell,
        a_recent(RecentKind::Document, Some(here), ""),
        a_recent(RecentKind::Chat, None, "Plans"),
        a_recent(RecentKind::Chat, None, "One too many"),
    ]);
    let shown: Vec<_> = surface
        .shown_recents()
        .into_iter()
        .map(|recent| (recent.title, recent.place))
        .collect();
    let expected = [
        ("Appearance", "Settings"),
        ("Inbox", "Task list"),
        ("PowerShell", "D:\\build \u{b7} Shell"),
        ("Untitled", "Document"),
        ("Plans", "Chat"),
    ];
    assert_eq!(shown.len(), 5, "{shown:?}");
    for ((title, place), (a_title, a_place)) in shown.iter().zip(expected) {
        assert_eq!((title.as_str(), place.as_str()), (a_title, a_place));
    }
}

/// With every workspace in sight, a row says which one it is in.
#[test]
fn recent_names_the_workspace_when_all_are_shown() {
    let (profile, workspace) = (ProfileId::new(), WorkspaceId::new());
    let mut surface = in_app(LauncherFrame::Compact);
    with_catalog(&mut surface, profile, workspace);
    let item = a_recent(RecentKind::Canvas, Some(workspace), "Sketch");
    surface.recents = Some(vec![item.clone()]);
    assert_eq!(surface.shown_recents()[0].place, "Roadmap \u{b7} Canvas");
    surface.select(Stop::Recent(0));
    surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::CONTROL);
    assert_eq!(
        surface.take_action(),
        Some(LauncherAction::Recent {
            item,
            disposition: Disposition::NewWindow,
        })
    );
}

/// **Clear empties the list at once and tells the gateway.**
#[test]
fn clear_forgets_what_was_opened_here_and_in_the_gateway() {
    let (reader, _response_tx, _request_rx) = SearchReader::test_pair();
    let mut surface = in_app(LauncherFrame::NewTab);
    surface.reader = Some(reader);
    surface.selected_profile = Some(ProfileId::new());
    surface.recents = Some(vec![a_recent(RecentKind::Chat, None, "Plans")]);
    assert!(!is_drawn(&mut surface, Press::Command(Command::NewShell)));
    let (x, y) = middle_of(&mut surface, Press::ClearRecent);
    assert!(surface.mouse_down(x, y, false));
    assert!(surface.shown_recents().is_empty());
    assert!(!is_drawn(&mut surface, Press::ClearRecent));
    // The page is a fresh one again, with the way to the guide.
    let (x, y) = middle_of(&mut surface, Press::Command(Command::Welcome));
    surface.mouse_down(x, y, false);
    assert!(matches!(
        surface.take_action(),
        Some(LauncherAction::Command {
            command: Command::Welcome,
            ..
        })
    ));
}

/// Before the first answer nothing says that nothing was ever opened.
#[test]
fn an_unanswered_recent_list_is_not_called_empty() {
    let mut surface = in_app(LauncherFrame::NewTab);
    assert!(surface.lay_out().frame.rect_of("Note").is_none());
    surface.recents = Some(Vec::new());
    assert!(surface.lay_out().frame.rect_of("Note").is_some());
}

/// **What can be started needs no Store**: the tiles stay under its warning.
#[test]
fn the_tiles_stay_while_the_store_is_down() {
    let mut surface = in_app(LauncherFrame::Compact);
    surface.recents = Some(vec![a_recent(RecentKind::Chat, None, "Plans")]);
    surface.set_availability_warning(Some("Not answering.".into()));
    assert!(is_drawn(
        &mut surface,
        Press::Stop(Stop::New(NewItem::Shell))
    ));
    assert!(is_drawn(&mut surface, Press::Stop(Stop::Recent(0))));
}

/// **Esc in an empty new tab stays in it**: closing a tab is another key's.
#[test]
fn escape_closes_the_panel_and_never_the_tab() {
    let mut tab = in_app(LauncherFrame::NewTab);
    press(&mut tab, NamedKey::Escape);
    assert!(tab.take_window_request().is_none());
    let mut panel = in_app(LauncherFrame::Compact);
    press(&mut panel, NamedKey::Escape);
    assert!(panel.take_window_request().is_some());
}

/// The column of a tab stands in its middle, and the box does not move when
/// something is typed into it.
#[test]
fn a_tabs_column_is_centred_and_its_search_box_holds_still() {
    let mut surface = in_app(LauncherFrame::NewTab);
    for (width, height) in [(1280.0, 800.0), (700.0, 500.0), (360.0, 300.0)] {
        surface.query.set_text(&mut surface.engine, "");
        surface.set_viewport(width, height);
        surface.lay_out();
        let empty = surface.rect_of(crate::elements::BOX_KEY);
        assert!(empty.w <= 640.0);
        assert!((empty.x * 2.0 + empty.w - width).abs() < 1.0, "{width}");
        set_query(&mut surface, "roof");
        surface.lay_out();
        assert_eq!(surface.rect_of(crate::elements::BOX_KEY), empty);
    }
}
