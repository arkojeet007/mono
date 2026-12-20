// SPDX-License-Identifier: MPL-2.0

//! The `#tag` and `/key` choosers.

use super::*;

/// **The popover opens on a `#` token and only there.** The rule is
/// `koru-tagname`'s, the same one the store's query parser reads a filter
/// with, so the box cannot offer a completion that would not become one.
#[test]
fn the_completion_opens_on_a_hash_token() {
    let mut surface = surface_with_tags();
    type_str(&mut surface, "fun");
    assert_eq!(surface.menu, SearchMenu::None, "a bare word is not a tag");

    let mut surface = surface_with_tags();
    type_str(&mut surface, "#fu");
    assert_eq!(surface.menu, SearchMenu::Tags);
    assert_eq!(surface.tag_hits.len(), 3, "fun and its two children");

    let mut surface = surface_with_tags();
    type_str(&mut surface, "a#b");
    assert_eq!(surface.menu, SearchMenu::None, "mid-word is ordinary text");
}

/// A token naming nothing offers nothing, rather than an empty panel.
#[test]
fn a_token_that_matches_no_tag_opens_nothing() {
    let mut surface = surface_with_tags();
    type_str(&mut surface, "#zzz");
    assert_eq!(surface.menu, SearchMenu::None);
}

/// **A `/` in the token narrows to a branch**, the way it does in the
/// editor's chooser — which is the whole reason the matcher is shared.
#[test]
fn a_path_token_narrows_to_the_branch() {
    let mut surface = surface_with_tags();
    type_str(&mut surface, "#fun/h");
    assert_eq!(surface.tag_hits.len(), 1);
    assert_eq!(surface.tags[surface.tag_hits[0]].name, "fun/home");
}

/// Choosing replaces **only the token**, leaves the rest of the query
/// alone, and closes.
#[test]
fn choosing_replaces_the_token_and_closes() {
    let mut surface = surface_with_tags();
    type_str(&mut surface, "hello #fu");
    assert_eq!(surface.menu, SearchMenu::Tags);
    let row = surface
        .tag_hits
        .iter()
        .position(|&i| surface.tags[i].name == "fun/home")
        .expect("fun/home is on offer");
    surface.activate_popover_row(row);

    assert_eq!(surface.query.raw_text(), "hello #fun/home ");
    assert_eq!(surface.menu, SearchMenu::None);
    assert!(surface.tag_token.is_none());
    assert_eq!(
        surface.query.caret(),
        "hello #fun/home ".len(),
        "and the caret is past the space, ready for the next word"
    );
}

/// **Escape closes and writes nothing.** There is no undo to offer because
/// nothing was changed.
#[test]
fn escape_closes_the_completion_and_changes_no_text() {
    let mut surface = surface_with_tags();
    type_str(&mut surface, "#fu");
    let before = surface.query.raw_text().to_owned();
    assert!(surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty(),));
    assert_eq!(surface.menu, SearchMenu::None);
    assert_eq!(surface.query.raw_text(), before);
}

/// **The results list must not move while the completion owns the
/// keyboard.** This is the rule `menu_selected` already exists to keep for
/// the profile picker, applied to one more popover.
#[test]
fn arrows_move_the_completion_and_not_the_results() {
    let mut surface = surface_with_tags();
    type_str(&mut surface, "#fu");
    // **After typing, not before**: a keystroke resets the results
    // selection to the top, which is its own correct behaviour and would
    // otherwise be mistaken here for the popover moving it.
    surface.selected = Some(Stop::Hit(2));
    assert_eq!(surface.menu_selected, Some(0));

    for _ in 0..2 {
        assert!(surface.key(
            &Key::Named(NamedKey::ArrowDown),
            None,
            ModifiersState::empty(),
        ));
    }
    assert_eq!(surface.menu_selected, Some(2));
    assert_eq!(
        surface.selected,
        Some(Stop::Hit(2)),
        "the hit under Enter did not move"
    );
}

/// Moving the caret out of the token closes the list even though no
/// character changed — which is why the refresh does not sit behind the
/// `changed` guard.
#[test]
fn leaving_the_token_closes_the_completion() {
    let mut surface = surface_with_tags();
    type_str(&mut surface, "#fu ");
    assert_eq!(surface.menu, SearchMenu::None, "the space ended the token");
}

/// **The caret has to be touching the tag**, and a *complete* name is not a
/// special case: `#fun` with the caret against it still offers, and one
/// space later it does not.
///
/// Reported from a build that predated the fix for it, which is why the
/// boundary is pinned from both sides here rather than only the closing
/// one — a test that says "closed" and never says "open" would also pass
/// on a popover that had stopped working altogether.
#[test]
fn a_completed_name_offers_while_touched_and_closes_after_a_space() {
    let mut surface = surface_with_tags();
    type_str(&mut surface, "#fun");
    assert_eq!(
        surface.menu,
        SearchMenu::Tags,
        "the caret is against the name, so the branch is still on offer"
    );

    type_str(&mut surface, " ");
    assert_eq!(surface.menu, SearchMenu::None);
    assert!(surface.tag_token.is_none(), "and the token went with it");
    assert!(surface.tag_hits.is_empty());
}

/// A scope change throws both tables away: completing against a workspace
/// the search would not look in offers a filter that finds nothing.
#[test]
fn changing_the_scope_invalidates_the_tables() {
    let mut surface = surface_with_tags();
    surface.definitions = filters::digest(&a_scope_of_definitions());
    type_str(&mut surface, "#fu");
    assert_eq!(surface.menu, SearchMenu::Tags);

    surface.invalidate_scope_tables();
    assert!(surface.tags.is_empty());
    assert!(surface.definitions.is_empty());
    assert!(
        !surface.scope_tables_requested,
        "and they will be asked for again"
    );
    assert_eq!(surface.menu, SearchMenu::None);
}

// ------------------------------------------------------ the `/key` chooser

/// **The chooser opens on a `/` token and only there.** The rule is
/// `koru_tagname::token_at`'s — the same one `#` uses — so a date and a
/// path stay the text they have always been.
#[test]
fn the_chooser_opens_on_a_slash_token() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/pri");
    assert_eq!(surface.menu, SearchMenu::Filters);
    assert_eq!(offered(&surface), ["Priority"]);

    for text in ["10/28", "and/or", "/nonesuch"] {
        let mut surface = surface_with_filters();
        type_str(&mut surface, text);
        assert_eq!(surface.menu, SearchMenu::None, "{text} is ordinary text");
    }
}

/// A bare `/` offers everything the scope can be filtered on — and
/// **`koru.tag` is not among them**: its options are the tag table, and `#`
/// is already its grammar.
#[test]
fn a_bare_slash_offers_the_filterable_attributes() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/");
    assert_eq!(offered(&surface), ["Color", "Due", "Priority", "Effort"]);
}

/// **The row a workspace invented, with no code that knows its name.**
/// `user.effort` is offered, is spelled by its last segment, and its type
/// decides that it opens a field rather than a list.
#[test]
fn a_custom_definition_is_offered_and_opens_the_editor_its_type_implies() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/eff");
    assert_eq!(offered(&surface), ["Effort"]);

    surface.activate_popover_row(0);
    assert_eq!(surface.query.raw_text(), "/effort ");
    assert_eq!(
        surface.filter_editor(),
        Some(filters::FilterEditor::Field),
        "a number is typed, not picked"
    );
    assert_eq!(surface.menu_row_count(), 1, "one line of guidance");
    assert_eq!(
        surface.menu_selected, None,
        "and a hint is not something Enter chooses"
    );
}

/// **The whole contract, end to end.** Choosing a key opens its values;
/// choosing a value writes the filter into the box, sends it as
/// `SearchQuery.attributes` with the right kinds, and leaves nothing of it
/// in the text the store searches for.
#[test]
fn choosing_a_key_then_a_value_sends_a_filter_and_strips_it_from_the_text() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "quarterly /pri");
    surface.activate_popover_row(0);
    assert_eq!(surface.query.raw_text(), "quarterly /priority ");
    assert_eq!(
        offered(&surface),
        ["low", "medium", "high", "urgent"],
        "the value list opened in the same gesture"
    );
    assert_eq!(
        surface.menu_selected,
        Some(0),
        "and a list of values is pickable — only a field's hint is not"
    );

    type_str(&mut surface, "hi");
    assert_eq!(offered(&surface), ["high"]);
    surface.activate_popover_row(0);
    assert_eq!(surface.query.raw_text(), "quarterly /priority high ");
    assert_eq!(surface.menu, SearchMenu::None);

    let query = surface.search_query(0);
    assert_eq!(query.text, "quarterly");
    assert_eq!(query.attributes.len(), 1);
    assert_eq!(query.attributes[0].key, "koru.priority");
    assert_eq!(query.attributes[0].values, ["high"]);
    assert_eq!(
        query.attributes[0].kinds,
        ["text"],
        "a select's token is stored as text, and a filter naming no kind matches nothing"
    );
}

/// The custom number attribute filters with a comparison and no new code —
/// the test that says the design is general rather than four special cases.
#[test]
fn a_custom_number_filters_with_a_comparison() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/effort >3");
    let query = surface.search_query(0);
    assert!(query.text.is_empty());
    assert_eq!(query.attributes.len(), 1);
    assert_eq!(query.attributes[0].key, "user.effort");
    assert_eq!(
        query.attributes[0].op,
        koru_store_wire::search::AttrOp::After
    );
    assert_eq!(query.attributes[0].values, ["3"]);
    assert_eq!(query.attributes[0].kinds, ["number"]);
}

/// **Escape closes and writes nothing**, and a press outside does the same.
#[test]
fn escape_and_a_press_outside_close_the_chooser_and_change_no_text() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/pri");
    let before = surface.query.raw_text().to_owned();
    assert!(surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()));
    assert_eq!(surface.menu, SearchMenu::None);
    assert_eq!(surface.query.raw_text(), before);

    let mut surface = surface_with_filters();
    type_str(&mut surface, "/pri");
    assert_eq!(surface.menu, SearchMenu::Filters);
    // Well below the popover, which hangs off the query box at the top.
    surface.mouse_down(20.0, 380.0, false);
    assert_eq!(surface.menu, SearchMenu::None);
    assert_eq!(surface.query.raw_text(), before);
}

/// **The results list must not move while the chooser owns the keyboard.**
/// The same rule `menu_selected` keeps for the tag completion and the
/// profile picker, applied to one more popover.
#[test]
fn arrows_move_the_chooser_and_not_the_results() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/");
    // After typing, not before: a keystroke resets the results selection to
    // the top, which would otherwise be mistaken here for the popover
    // moving it.
    surface.selected = Some(Stop::Hit(2));
    assert_eq!(surface.menu_selected, Some(0));

    for _ in 0..2 {
        assert!(surface.key(
            &Key::Named(NamedKey::ArrowDown),
            None,
            ModifiersState::empty(),
        ));
    }
    assert_eq!(surface.menu_selected, Some(2));
    assert_eq!(
        surface.selected,
        Some(Stop::Hit(2)),
        "the hit under Enter did not move"
    );
}

/// Moving the caret out of the filter closes the chooser even though no
/// character changed.
#[test]
fn leaving_the_filter_closes_the_chooser() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/priority high ");
    assert_eq!(surface.menu, SearchMenu::None);
    assert!(surface.filter_context.is_none());
}

/// **Nothing per keystroke touches the store.** The tables are asked for
/// once, on the first sigil typed, and the narrowing is local from then on.
#[test]
fn the_tables_are_asked_for_once_and_narrowing_is_local() {
    let (reader, _responses, _requests, background) =
        reader::SearchReader::test_pair_with_background();
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);
    surface.reader = Some(reader);
    surface.definitions = filters::digest(&a_scope_of_definitions());

    type_str(&mut surface, "/priority");
    let asked = background
        .try_iter()
        .filter(|work| matches!(work, reader::BackgroundWork::ScopeTables(_)))
        .count();
    assert_eq!(asked, 1, "one request for nine keystrokes");
}
