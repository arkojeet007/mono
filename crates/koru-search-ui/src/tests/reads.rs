// SPDX-License-Identifier: MPL-2.0

//! Answers arriving late, out of order, or after a reopen.

use super::*;

#[test]
fn reopening_restores_the_same_result_by_stable_identity() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let first = hit(profile, workspace, &a_node_id());
    let selected = hit(profile, workspace, &a_node_id());
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = vec![selected.clone(), first];
    surface.selection_restore = Some(state::SearchSessionSelection {
        context: surface.selection_context(),
        hit_key: hit_key(&selected),
        // The item used to rank second; identity wins after it moves.
        index: 1,
    });

    assert!(!surface.apply_selection_restore());
    assert_eq!(surface.selected_hit(), Some(0));
    assert!(surface.selection_restore.is_none());
}

#[test]
fn reopening_falls_back_to_the_saved_position_if_the_result_disappeared() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = (0..6)
        .map(|_| hit(profile, workspace, &a_node_id()))
        .collect();
    surface.selection_restore = Some(state::SearchSessionSelection {
        context: surface.selection_context(),
        hit_key: "result-that-no-longer-exists".into(),
        index: 4,
    });

    assert!(!surface.apply_selection_restore());
    assert_eq!(surface.selected_hit(), Some(4));
}

#[test]
fn reopening_loads_later_pages_before_restoring_a_deep_selection() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "shortcuts");
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = (0..50)
        .map(|_| hit(profile, workspace, &a_node_id()))
        .collect();
    surface.page.next_offset = Some(50);
    let selection = state::SearchSessionSelection {
        context: surface.selection_context(),
        hit_key: "result-on-a-later-page".into(),
        index: 73,
    };
    surface.selection_restore = Some(selection.clone());

    assert!(surface.apply_selection_restore());
    assert_eq!(surface.selection_restore, Some(selection));
    assert_eq!(surface.selected_hit(), Some(0));
}

#[test]
fn a_replacement_request_keeps_the_last_complete_page_mounted() {
    let (reader, _response_tx, request_rx) = SearchReader::test_pair();
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let retained = hit(profile, workspace, &a_node_id());
    let mut surface = LauncherSurface::new();
    surface.reader = Some(reader);
    surface.pending_read = None;
    surface.pending_replace = None;
    surface.page.hits = vec![retained.clone()];
    surface.query.set_text(&mut surface.engine, "new query");
    // Global Search cannot issue a query until Store's lifecycle catalog
    // has established profile access and workspace exclusions. This case
    // is about page replacement, so give it that prerequisite before
    // blocking on the request it is meant to assert.
    with_catalog(&mut surface, profile, workspace);

    surface.refresh();

    request_rx.recv().unwrap();
    assert_eq!(surface.page.hits, vec![retained]);
    assert!(surface.replacing_results());
}

#[test]
fn global_search_waits_for_lifecycle_catalog_before_querying() {
    let (reader, response_tx, request_rx) = SearchReader::test_pair();
    let owner = ProfileId::new();
    let archived = WorkspaceId::new();
    let active = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.reader = Some(reader);
    surface.catalog_ready = false;
    surface.pending_catalog = true;
    surface.pending_read = None;
    surface.pending_replace = None;
    surface.query.set_text(&mut surface.engine, "roadmap");

    surface.refresh();

    assert!(request_rx.try_recv().is_err());
    assert!(surface.replacing_results());
    assert!(surface.maintenance_deadline().is_some());

    response_tx
        .send(SearchReadResponse {
            seq: 0,
            result: SearchReadResult::Catalog(Catalog::for_test_with_lifecycle(
                vec![
                    (archived, "Archive".into(), owner, true, false),
                    (active, "Active".into(), owner, false, false),
                ],
                vec![],
            )),
        })
        .unwrap();
    assert!(surface.apply_ready_reads());
    assert!(!surface.pending_catalog);

    let request = request_rx.recv().unwrap();
    let SearchReadKind::FederatedPage { query, .. } = request.into_kind() else {
        panic!("the shared surface must use federated search")
    };
    assert_eq!(query.workspaces, vec![active]);
    assert!(!query.workspaces.contains(&archived));
}

#[test]
fn an_old_in_flight_page_cannot_replace_the_newest_query() {
    let (reader, response_tx, _request_rx) = SearchReader::test_pair();
    let mut surface = LauncherSurface::new();
    surface.reader = Some(reader);
    let retained = hit(ProfileId::new(), WorkspaceId::new(), &a_node_id());
    surface.page.hits = vec![retained.clone()];
    surface.pending_read = Some(2);
    surface.pending_replace = Some(2);

    response_tx
        .send(SearchReadResponse {
            seq: 1,
            result: SearchReadResult::Page {
                append: false,
                result: Ok(SearchResponse {
                    page: SearchPage {
                        hits: vec![hit(ProfileId::new(), WorkspaceId::new(), &a_node_id())],
                        next_offset: None,
                        updating_workspaces: Vec::new(),
                        corrected_query: None,
                        reading: None,
                        request_seq: 1,
                    },
                    facets: None,
                    recent_queries: None,
                }),
            },
        })
        .unwrap();

    assert!(!surface.apply_ready_reads());
    assert_eq!(surface.page.hits, vec![retained]);
    assert_eq!(surface.pending_read, Some(2));
    assert_eq!(surface.pending_replace, Some(2));
}

#[test]
fn retained_rows_are_inert_until_the_matching_page_arrives() {
    let (reader, response_tx, _request_rx) = SearchReader::test_pair();
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let old_node = a_node_id();
    let new_node = a_node_id();
    let mut surface = LauncherSurface::new();
    surface.reader = Some(reader);
    with_catalog(&mut surface, profile, workspace);
    surface.page.hits = vec![hit(profile, workspace, &old_node)];
    surface.pending_read = Some(2);
    surface.pending_replace = Some(2);

    surface.request_open(Disposition::CurrentWindow);
    assert!(surface.take_target().is_none());

    response_tx
        .send(SearchReadResponse {
            seq: 2,
            result: SearchReadResult::Page {
                append: false,
                result: Ok(SearchResponse {
                    page: SearchPage {
                        hits: vec![hit(profile, workspace, &new_node)],
                        next_offset: None,
                        updating_workspaces: Vec::new(),
                        corrected_query: None,
                        reading: None,
                        request_seq: 2,
                    },
                    facets: None,
                    recent_queries: None,
                }),
            },
        })
        .unwrap();

    assert!(surface.apply_ready_reads());
    assert!(!surface.replacing_results());
    surface.request_open(Disposition::CurrentWindow);
    assert!(matches!(
        surface.take_target(),
        Some(Target::Store {
            node: Some(node),
            ..
        }) if node == new_node
    ));
}

/// **Zero hits while the index is still building is not a verdict.** The
/// line that said so began "No current matches", which is the half a person
/// reads — and reads as final.
#[test]
fn an_empty_page_from_a_workspace_still_indexing_does_not_read_as_final() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "#newworld");
    assert_eq!(surface.indexing_heading(), None, "nothing is updating");

    surface.page.updating_workspaces = vec![WorkspaceId::new().to_storage()];
    assert_eq!(
        surface.indexing_heading().as_deref(),
        Some("Still indexing one workspace…")
    );

    surface.page.updating_workspaces = (0..15).map(|_| WorkspaceId::new().to_storage()).collect();
    assert_eq!(
        surface.indexing_heading().as_deref(),
        Some("Still indexing 15 workspaces…")
    );
}

#[test]
fn ai_result_keeps_exact_block_identity_and_can_be_excluded_immediately() {
    let (reader, response_tx, request_rx) = SearchReader::test_pair();
    let chat = ChatId::new();
    let message = MessageId::new();
    let block = MessageBlockId::new();
    let mut surface = LauncherSurface::new();
    surface.reader = Some(reader);
    with_catalog(&mut surface, ProfileId::new(), WorkspaceId::new());
    surface.query.set_text(&mut surface.engine, "answer");
    surface.pending_read = Some(7);
    surface.pending_replace = Some(7);
    response_tx
        .send(SearchReadResponse {
            seq: 7,
            result: SearchReadResult::FederatedPage {
                append: false,
                result: Ok(koru_api_client::FederatedSearchResponse {
                    recents: None,
                    recents_cleared_at_ms: None,
                    page: koru_api_client::FederatedSearchPage {
                        hits: vec![koru_api_client::FederatedSearchHit::Ai {
                            hit: koru_ai_core::AiSearchHit {
                                chat_id: chat,
                                message_id: message,
                                block_id: block,
                                chat_title: "Planning".into(),
                                snippet: "An answer".into(),
                                spans: vec![koru_ai_core::AiSearchSpan { start: 3, end: 9 }],
                                score: 1.0,
                                profile_id: None,
                            },
                        }],
                        next_cursor: None,
                        updating_workspaces: Vec::new(),
                        request_seq: 7,
                        corrected_query: None,
                        reading: None,
                    },
                    facets: None,
                    recent_queries: None,
                    sources: Vec::new(),
                }),
            },
        })
        .unwrap();
    assert!(surface.apply_ready_reads());
    assert_eq!(surface.page.hits.len(), 1);
    assert!(
        surface
            .ai_targets
            .contains_key(&hit_key(&surface.page.hits[0]))
    );
    surface.request_open(Disposition::CurrentWindow);
    assert_eq!(
        surface.take_target(),
        Some(Target::Chat {
            chat,
            message,
            block,
            profile: None,
            disposition: Disposition::CurrentWindow,
        })
    );

    surface.menu = SearchMenu::Workspaces;
    surface.activate_popover_row(0);
    assert!(!surface.include_ai);
    assert!(surface.page.hits.is_empty());
    let request = request_rx.recv().unwrap();
    assert!(matches!(
        request.into_kind(),
        SearchReadKind::FederatedPage {
            include_ai: false,
            ..
        }
    ));
}

/// Every key asks again. The page emptied to *Searching…* and filled again
/// each time: its heading, the places left to look and the line about pictures
/// all went and came back.
#[test]
fn the_page_stands_still_between_the_answers_to_two_keys() {
    let (reader, response_tx, _request_rx) = SearchReader::test_pair();
    let mut surface = in_app(LauncherFrame::Compact);
    surface.reader = Some(reader);
    let (profile, workspace) = (ProfileId::new(), WorkspaceId::new());
    with_catalog(&mut surface, profile, workspace);
    surface.scope = SearchScope::Workspace {
        profile,
        workspace,
        name: "Roadmap".into(),
    };
    surface
        .offer
        .answered(offer::tests::offered(), Instant::now());

    let nothing = |seq| SearchReadResponse {
        seq,
        result: SearchReadResult::Page {
            append: false,
            result: Ok(SearchResponse {
                page: SearchPage {
                    hits: Vec::new(),
                    next_offset: None,
                    updating_workspaces: Vec::new(),
                    corrected_query: None,
                    reading: Some(koru_store_wire::search::ReadingCounts {
                        unread: 1,
                        total: 1,
                        needs_reader: 1,
                        not_here: 0,
                        offer: true,
                    }),
                    request_seq: seq,
                },
                facets: None,
                recent_queries: None,
            }),
        },
    };
    // What is under the search box: the first new thing's place, and the line
    // about pictures.
    let under = |surface: &mut LauncherSurface| {
        let task = middle_of(surface, view::Press::Stop(Stop::Create(0)));
        (task, surface.offer_view().map(|line| line.sentence))
    };

    type_str(&mut surface, "cal");
    assert!(surface.first_answer_pending());
    response_tx.send(nothing(surface.request_seq)).unwrap();
    assert!(surface.apply_ready_reads());
    let before = under(&mut surface);
    assert!(before.1.is_some(), "the line about pictures is there");

    type_str(&mut surface, "l");
    assert!(surface.replacing_results());
    assert_eq!(under(&mut surface), before, "waiting moves nothing");
    let answered = surface.answered.as_ref().map(|old| old.words.as_str());
    assert_eq!(
        answered,
        Some("cal"),
        "nothing is claimed about the new word"
    );

    response_tx.send(nothing(surface.request_seq)).unwrap();
    assert!(surface.apply_ready_reads());
    assert_eq!(under(&mut surface), before);

    // Looking somewhere else is another question.
    surface.toggle_deleted_pages();
    assert!(surface.first_answer_pending());
}
