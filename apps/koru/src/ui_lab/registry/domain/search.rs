// SPDX-License-Identifier: MPL-2.0

//! **`koru-search-ui`**: its surfaces, controls and support, a record each,
//! written from the source they name. `registry/MANIFEST.md` lists the
//! files read, the modules excluded and why, and what building each
//! surface needs.

use super::*;

const OWNER: &str = "koru-search-ui";

const ENTITY_SEARCH: &str = "crates/koru-search-ui/src/entity_search.rs";
const HOST: &str = "crates/koru-search-ui/src/host.rs";
const MODAL: &str = "crates/koru-search-ui/src/modal.rs";
const OFFER: &str = "crates/koru-search-ui/src/offer.rs";
const SURFACE: &str = "crates/koru-search-ui/src/surface.rs";

/// Every record of this crate, in the order the navigator lists them.
pub(super) const RECORDS: &[Entry] = &[
    // Construction: pure: new(viewport) computes the panel rect (680 by 500 at
    // most, inside 16-unit margins, top at 96 when it fits) and stores it with
    // the viewport; draw borrows a host's &mut SearchSurface, resizes it to
    // the panel and paints scrim, floating panel, clipped surface and border
    record(
        "C-SEARCH-MODAL",
        "SearchModal",
        Key::UiLabSearchOverlayName,
        Key::UiLabSearchOverlayPurpose,
        Family::Compositions,
        Kind::DomainComposition,
        Some("C-OVERLAY"),
        &["SearchModal"],
        source(OWNER, "koru_search_ui", MODAL),
        [
            (Platform::Windows, Availability::Existing),
            (Platform::MacOs, Availability::SharedSourceUnverified),
            (Platform::Linux, Availability::SharedSourceUnverified),
            (Platform::Android, Availability::Unavailable),
            (Platform::Ios, Availability::Unavailable),
        ],
        &[
            painter("koru_search_ui::SearchModal"),
            painter("koru_search_ui::SearchModal::new"),
            support("koru_search_ui::SearchModal::bounds"),
            painter("koru_search_ui::SearchModal::draw"),
        ],
    ),
    // Construction: services and side effects: new, new_at, for_workspace and
    // for_workspace_at all go through with_scope_at (surface.rs), which starts
    // SearchReader (two named threads dialling the store on this channel, or
    // at --root) unless cfg(test) or the no-reader feature, asks it for the
    // catalog, and seeds query, sort, profile and selection from the process
    // session state (state::search_session, which reads the persisted choices
    // file once a host has named one with persist_choices_in); Default is
    // new()
    record(
        "C-SEARCH-SURFACE",
        "SearchSurface",
        Key::UiLabSearchPanelName,
        Key::UiLabSearchPanelPurpose,
        Family::Compositions,
        Kind::DomainComposition,
        None,
        &[],
        source(OWNER, "koru_search_ui", SURFACE),
        DESKTOP_NOT_ON_PHONES,
        &[
            // The one line about pictures and scans (reconciled against
            // main, 17 November 2026): what it says and the answers under it.
            support("koru_search_ui::LineView"),
            support_with(
                "koru_search_ui::LineAction",
                &[values(
                    Key::UiLabControlKind,
                    "koru_search_ui::LineAction",
                    OFFER,
                    Declared::Enum,
                    &[
                        literal("TurnOn"),
                        literal("TurnOff"),
                        literal("NotNow"),
                        literal("Stop"),
                        literal("TryAgain"),
                    ],
                )],
            ),
            support("koru_search_ui::import_summary"),
            support("koru_search_ui::install_line"),
            painter_with(
                "koru_search_ui::LauncherSurface",
                &[values(
                    Key::UiLabControlMode,
                    "koru_search_ui::LauncherSurface",
                    SURFACE,
                    Declared::Functions,
                    &[
                        labelled("new", Key::UiLabOptionAllWorkspaces),
                        labelled("for_workspace", Key::UiLabOptionOneWorkspace),
                    ],
                )],
            ),
            painter("koru_search_ui::LauncherSurface::new"),
            painter("koru_search_ui::LauncherSurface::new_at"),
            painter("koru_search_ui::LauncherSurface::for_workspace"),
            painter("koru_search_ui::LauncherSurface::for_workspace_at"),
            painter("koru_search_ui::LauncherSurface::draw"),
            support("koru_search_ui::LauncherSurface::key"),
            support("koru_search_ui::LauncherSurface::mouse_down"),
            support("koru_search_ui::LauncherSurface::mouse_move"),
            support("koru_search_ui::LauncherSurface::mouse_up"),
            support("koru_search_ui::LauncherSurface::mouse_double_click"),
            support("koru_search_ui::LauncherSurface::scroll_by"),
            support("koru_search_ui::LauncherSurface::set_viewport"),
            support("koru_search_ui::LauncherSurface::cursor_icon"),
            support("koru_search_ui::LauncherSurface::maintain"),
            support("koru_search_ui::LauncherSurface::animating"),
            support("koru_search_ui::LauncherSurface::resume"),
            support("koru_search_ui::LauncherSurface::resume_in_workspace"),
            support("koru_search_ui::LauncherSurface::workspace_scope"),
            support("koru_search_ui::LauncherSurface::semantics"),
            support("koru_search_ui::LauncherSurface::set_pinned"),
            support("koru_search_ui::LauncherSurface::host_in_app"),
            support("koru_search_ui::LauncherSurface::set_new_defaults"),
            support("koru_search_ui::LauncherSurface::set_host"),
            support("koru_search_ui::LauncherSurface::set_places"),
            support("koru_search_ui::LauncherSurface::take_action"),
            support("koru_search_ui::LauncherSurface::recents_cleared"),
            support("koru_search_ui::LauncherSurface::view_mode"),
            support("koru_search_ui::LauncherSurface::popover_mode"),
            support("koru_search_ui::LauncherSurface::field_state"),
            support("koru_search_ui::LauncherSurface::set_placeholder"),
            support("koru_search_ui::LauncherSurface::set_availability_warning"),
            support("koru_search_ui::LauncherSurface::set_host_warning"),
            support("koru_search_ui::LauncherSurface::dictation_field"),
            support("koru_search_ui::LauncherSurface::enable_directory_results"),
            support("koru_search_ui::LauncherSurface::set_directory_warning"),
            support("koru_search_ui::LauncherSurface::take_directory_target"),
            support("koru_search_ui::LauncherSurface::take_target"),
            support("koru_search_ui::LauncherSurface::take_window_request"),
            support_with(
                "koru_search_ui::Target",
                &[values(
                    Key::UiLabControlKind,
                    "koru_search_ui::Target",
                    HOST,
                    Declared::Enum,
                    &[
                        literal("Store"),
                        literal("List"),
                        literal("Task"),
                        literal("Chat"),
                        literal("Place"),
                    ],
                )],
            ),
            support_with(
                "koru_search_ui::Disposition",
                &[values(
                    Key::UiLabControlValues,
                    "koru_search_ui::Disposition",
                    HOST,
                    Declared::Enum,
                    &[
                        literal("CurrentWindow"),
                        literal("Split"),
                        literal("NewWindow"),
                    ],
                )],
            ),
            support("koru_search_ui::Create"),
            support("koru_search_ui::Command"),
            support("koru_search_ui::LauncherAction"),
            support("koru_search_ui::LauncherFrame"),
            support("koru_search_ui::LauncherHost"),
            support("koru_search_ui::NewDefaults"),
            support("koru_search_ui::NewItem"),
            support("koru_search_ui::PopoverMode"),
            support("koru_search_ui::SearchFieldState"),
            support("koru_search_ui::ViewMode"),
            support("koru_search_ui::SURFACE_RADIUS"),
            support("koru_search_ui::LauncherSurface::maintenance_deadline"),
        ],
    ),
    // Construction: services: new_at(root) starts a SearchReader (two threads
    // dialling the store) and asks it for the catalog unless cfg(test) or the
    // no-reader feature; new() is new_at(None), which in a normal build dials
    // the channel's default store
    record(
        "H-ENTITY-SEARCH",
        "EntitySearch",
        Key::UiLabSearchDocumentsName,
        Key::UiLabSearchDocumentsPurpose,
        Family::Controls,
        Kind::Support,
        None,
        &[],
        source(OWNER, "koru_search_ui", ENTITY_SEARCH),
        DESKTOP_NOT_ON_PHONES,
        &[
            host_only("koru_search_ui::EntitySearch"),
            support("koru_search_ui::EntitySearch::new"),
            host_only("koru_search_ui::EntitySearch::new_at"),
            host_only("koru_search_ui::EntitySearch::request"),
            host_only("koru_search_ui::EntitySearch::poll"),
            host_only("koru_search_ui::EntitySearch::pending"),
            support("koru_search_ui::EntitySearch::catalog_workspaces"),
            support("koru_search_ui::EntitySearch::request_outline"),
            support("koru_search_ui::EntitySearch::poll_outline"),
            support("koru_search_ui::EntitySearch::request_document_faces"),
            support("koru_search_ui::EntitySearch::poll_document_faces"),
            host_only("koru_search_ui::EntitySearchUpdate"),
            support("koru_search_ui::EntityDocument"),
            support("koru_search_ui::EntityWorkspace"),
        ],
    ),
];
