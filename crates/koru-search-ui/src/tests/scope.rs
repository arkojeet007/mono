// SPDX-License-Identifier: MPL-2.0

//! Which workspaces and profile a search covers.

use super::*;
use crate::view::{Elsewhere, Press};

#[test]
fn workspace_surface_scopes_queries_to_that_one_workspace() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let surface = LauncherSurface::for_workspace(profile, workspace, "Roadmap".into());

    // **Scope is a set of workspace ids now**, not a profile and a
    // workspace: that is the shape the store takes, and a profile is
    // resolved to the workspaces it owns before the query is sent.
    let query = surface.search_query(0);
    assert_eq!(query.workspaces, vec![workspace]);
    assert_eq!(surface.workspace_scope(), Some((profile, workspace)));
}

#[test]
fn standalone_surface_without_a_catalog_has_no_profile_scope() {
    let surface = LauncherSurface::new();
    let query = surface.search_query(0);

    // Production never sends this empty scope: `refresh` waits for the
    // catalog and a selected profile because empty means every partition.
    assert!(query.workspaces.is_empty());
    assert!(query.excluded_workspaces.is_empty());
    assert_eq!(surface.selected_profile, None);
    assert_eq!(surface.workspace_scope(), None);
}

#[test]
fn global_search_excludes_archived_and_softly_deleted_workspaces() {
    let owner = ProfileId::new();
    let active = WorkspaceId::new();
    let archived = WorkspaceId::new();
    let deleted = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.catalog = Catalog::for_test_with_lifecycle(
        vec![
            (active, "Active".into(), owner, false, false),
            (archived, "Archived".into(), owner, true, false),
            (deleted, "Deleted".into(), owner, false, true),
        ],
        vec![],
    );
    surface.selected_profile = Some(owner);

    let query = surface.search_query(0);
    assert_eq!(query.workspaces, vec![active]);
    assert!(query.excluded_workspaces.is_empty());
}

#[test]
fn workspace_filter_rows_exclude_archived_deleted_and_unknown_facets() {
    let owner = ProfileId::new();
    let active = WorkspaceId::new();
    let archived = WorkspaceId::new();
    let deleted = WorkspaceId::new();
    let unknown = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.catalog = Catalog::for_test_with_lifecycle(
        vec![
            (active, "Active".into(), owner, false, false),
            (archived, "Archived".into(), owner, true, false),
            (deleted, "Deleted".into(), owner, false, true),
        ],
        vec![],
    );
    surface.catalog_ready = true;
    surface.selected_profile = Some(owner);
    surface.facets = SearchFacets {
        workspaces: vec![
            SearchFacet {
                workspace: archived.to_storage(),
                workspace_name: "Archived".into(),
            },
            SearchFacet {
                workspace: active.to_storage(),
                workspace_name: "Active".into(),
            },
            SearchFacet {
                workspace: deleted.to_storage(),
                workspace_name: "Deleted".into(),
            },
            SearchFacet {
                workspace: unknown.to_storage(),
                workspace_name: "Unknown".into(),
            },
        ],
    };

    surface.menu = SearchMenu::Workspaces;
    // The source toggle is independent of the workspace facets below it.
    assert_eq!(surface.menu_row_count(), 2);
    assert_eq!(
        surface
            .workspace_facets()
            .map(|facet| facet.workspace_name.as_str())
            .collect::<Vec<_>>(),
        ["Active"]
    );
    surface.activate_popover_row(1);
    assert_eq!(surface.filters.excluded_workspaces(), [active.to_storage()]);
}

#[test]
fn archived_fallback_searches_only_live_archived_workspaces() {
    let owner = ProfileId::new();
    let other_owner = ProfileId::new();
    let active = WorkspaceId::new();
    let archived = WorkspaceId::new();
    let other_archived = WorkspaceId::new();
    let deleted_archive = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "missing");
    surface.page.hits.clear();
    surface.catalog = Catalog::for_test_with_lifecycle(
        vec![
            (active, "Active".into(), owner, false, false),
            (archived, "Archived".into(), owner, true, false),
            (
                other_archived,
                "Other archive".into(),
                other_owner,
                true,
                false,
            ),
            (deleted_archive, "Deleted archive".into(), owner, true, true),
        ],
        vec![],
    );
    surface.selected_profile = Some(owner);
    let (x, y) = middle_of(&mut surface, Press::Elsewhere(Elsewhere::Archived));

    assert!(surface.mouse_down(x, y, false));
    assert_eq!(surface.query.raw_text(), "missing");
    assert!(surface.archived_only);
    let query = surface.search_query(0);
    assert_eq!(query.workspaces, vec![archived]);
    assert!(!query.workspaces.contains(&active));
    assert!(!query.workspaces.contains(&other_archived));
    assert!(!query.workspaces.contains(&deleted_archive));
}

/// The selected profile reaches the Store as exactly its active workspaces.
#[test]
fn a_selected_profile_and_workspace_filter_both_reach_the_query() {
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();

    // A profile owning one workspace, as the catalog would have it.
    let owned = WorkspaceId::new();
    let owner = ProfileId::new();
    surface.catalog = Catalog::for_test(vec![(owned, "Owned".into(), owner)], vec![]);
    surface.select_profile(owner);

    surface
        .filters
        .toggle_workspace(&koru_store_wire::search::SearchFacet {
            workspace: workspace.to_storage(),
            workspace_name: "Roadmap".into(),
        });
    surface.sort = SearchSort::LastUsedWorkspace;

    let query = surface.search_query(0);
    assert_eq!(query.workspaces, vec![owned]);
    assert!(query.excluded_workspaces.contains(&workspace));
    assert_eq!(query.sort, SearchSort::LastUsedWorkspace);
}

#[test]
fn choosing_a_profile_replaces_results_and_queries_only_its_workspaces() {
    let alpha = ProfileId::new();
    let beta = ProfileId::new();
    let alpha_workspace = WorkspaceId::new();
    let beta_workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    surface.catalog = Catalog::for_test(
        vec![
            (alpha_workspace, "Alpha work".into(), alpha),
            (beta_workspace, "Beta work".into(), beta),
        ],
        vec![(alpha, "Alpha".into()), (beta, "Beta".into())],
    );
    surface.selected_profile = Some(alpha);
    surface.page.hits = vec![hit(alpha, alpha_workspace, &a_node_id())];
    surface.menu = SearchMenu::Profiles;

    surface.activate_popover_row(1);

    assert_eq!(surface.selected_profile, Some(beta));
    assert!(surface.page.hits.is_empty());
    assert_eq!(surface.search_query(0).workspaces, vec![beta_workspace]);
}

#[test]
fn a_result_outside_the_selected_profile_cannot_be_opened() {
    let selected = ProfileId::new();
    let owner = ProfileId::new();
    let workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "private");
    surface.catalog = Catalog::for_test(
        vec![(workspace, "Private".into(), owner)],
        vec![(selected, "Selected".into()), (owner, "Owner".into())],
    );
    surface.selected_profile = Some(selected);
    surface.page.hits = vec![hit(owner, workspace, &a_node_id())];

    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty(),));
    assert!(surface.take_target().is_none());
}

#[test]
fn no_result_action_switches_to_deleted_pages() {
    let mut surface = LauncherSurface::new();
    set_query(&mut surface, "missing");
    surface.page.hits.clear();
    let (x, y) = middle_of(&mut surface, Press::Elsewhere(Elsewhere::Deleted));

    assert!(surface.mouse_down(x, y, false));
    assert_eq!(surface.lifecycle, LifecycleFilter::Trash);
}

#[test]
fn workspace_no_result_action_expands_to_its_profile_without_clearing_query() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let other_profile = ProfileId::new();
    let other_workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::for_workspace(profile, workspace, "Roadmap".into());
    surface.catalog = Catalog::for_test(
        vec![
            (workspace, "Roadmap".into(), profile),
            (other_workspace, "Private".into(), other_profile),
        ],
        vec![(profile, "Work".into()), (other_profile, "Personal".into())],
    );
    set_query(&mut surface, "emoji");
    surface.page.hits.clear();
    let (x, y) = middle_of(&mut surface, Press::Elsewhere(Elsewhere::AllWorkspaces));

    assert!(surface.mouse_down(x, y, false));
    assert_eq!(surface.query.raw_text(), "emoji");
    assert_eq!(surface.workspace_scope(), None);
    assert_eq!(surface.selected_profile, Some(profile));
    let query = surface.search_query(0);
    assert_eq!(query.workspaces, vec![workspace]);
    assert!(!query.workspaces.contains(&other_workspace));
}

#[test]
fn ctrl_space_expands_workspace_search_to_its_profile_without_clearing_query() {
    let profile = ProfileId::new();
    let workspace = WorkspaceId::new();
    let sibling = WorkspaceId::new();
    let other_profile = ProfileId::new();
    let other_workspace = WorkspaceId::new();
    let mut surface = LauncherSurface::for_workspace(profile, workspace, "Roadmap".into());
    surface.catalog = Catalog::for_test(
        vec![
            (workspace, "Roadmap".into(), profile),
            (sibling, "Notes".into(), profile),
            (other_workspace, "Private".into(), other_profile),
        ],
        vec![(profile, "Work".into()), (other_profile, "Personal".into())],
    );
    set_query(&mut surface, "emoji");

    assert!(surface.key(
        &Key::Named(NamedKey::Space),
        Some(" "),
        ModifiersState::CONTROL,
    ));
    assert_eq!(surface.query.raw_text(), "emoji");
    assert_eq!(surface.workspace_scope(), None);
    let query = surface.search_query(0);
    assert_eq!(query.workspaces, vec![workspace, sibling]);
    assert!(!query.workspaces.contains(&other_workspace));

    assert!(surface.key(
        &Key::Named(NamedKey::Space),
        Some(" "),
        ModifiersState::CONTROL,
    ));
    // Pressed again it narrows back: the chord is a toggle.
    assert!(surface.workspace_scope().is_some());
    assert_eq!(surface.query.raw_text(), "emoji");
}
