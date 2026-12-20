// SPDX-License-Identifier: MPL-2.0

mod chrome;
mod completion;
mod due;
pub(crate) mod everywhere;
mod home;
mod host_rows;
mod input;
pub(crate) mod pasted;
pub(crate) mod pending;
mod reads;
mod results;
mod scope;

use super::*;

use koru_api_client::SearchResponse;

pub(crate) fn set_query(surface: &mut LauncherSurface, text: &str) {
    surface.query.set_text(&mut surface.engine, text);
    // Tests that install their own page are modelling a completed read,
    // not the asynchronous landing-page request started by `new`.
    surface.pending_read = None;
    surface.pending_replace = None;
}

/// Tell a surface who owns the workspaces its fixture hits are in.
///
/// **Opening a result needs this.** The profile no longer rides on a hit,
/// so the surface asks the catalog whose workspace it is — and refuses the
/// navigation when nothing answers, which is the correct behaviour and
/// exactly what an empty test catalog would produce.
pub(crate) fn with_catalog(
    surface: &mut LauncherSurface,
    profile: ProfileId,
    workspace: WorkspaceId,
) {
    surface.catalog = Catalog::for_test(
        vec![(workspace, "Roadmap".into(), profile)],
        vec![(profile, "Profile".into())],
    );
    surface.selected_profile = Some(profile);
}

/// A node id, which is a **string** here.
///
/// The index stores one as text and this crate has no type for it — see the
/// module note. Minting a `DocumentId` is simply the shortest way to a
/// fresh uuid in a crate that holds no other id generator.
pub(crate) fn a_node_id() -> String {
    DocumentId::new().to_storage()
}

/// A hit as the store would answer with one.
///
/// **The profile is no longer on it**, so the parameter stays only to keep
/// every caller's shape — a hit belongs to a workspace, and whose workspace
/// that is comes from the catalog.
pub(crate) fn hit(_profile: ProfileId, workspace: WorkspaceId, node: &str) -> SearchHit {
    SearchHit {
        workspace: workspace.to_string(),
        workspace_name: "Roadmap".into(),
        document: Some(node.to_string()),
        node: Some(node.to_string()),
        document_kind: "page".into(),
        mime: None,
        kind: "document".into(),
        title: "Shortcuts".into(),
        breadcrumb: "Roadmap / Shortcuts".into(),
        breadcrumb_spans: Vec::new(),
        field: field::BODY.into(),
        snippet: "Shortcuts".into(),
        spans: vec![],
        lifecycle: Lifecycle::Live,
        trashed_at: None,
        trashed_by: None,
        score: 1.0,
        observed_modified_at_ms: None,
        workspace_last_used_at_ms: None,
        page: None,
        picture_name: None,
        list: None,
        task: None,
    }
}

/// A surface with a tag table, and nothing else set up.
fn surface_with_tags() -> LauncherSurface {
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);
    surface.tags = ["fun", "fun/home", "fun/outside", "later"]
        .iter()
        .enumerate()
        .map(|(i, name)| TagCompletion {
            name: (*name).to_owned(),
            color: None,
            uses: 10 - i,
            folded: koru_tagname::fold_segments(name),
        })
        .collect();
    // The reader is `None` under test, so nothing dials a store; say the
    // tables have already arrived so the completion does not ask for one.
    surface.scope_tables_requested = true;
    surface
}

/// The scope's attribute definitions as the store would answer them: the
/// four system ones a workspace always has, plus **one a workspace
/// invented**. That last row is what every filter test below is really
/// about — it must work with no code that knows its name.
fn a_scope_of_definitions() -> Vec<koru_store_wire::attributes::AttributeDefinition> {
    fn def(
        key: &str,
        label: &str,
        value_type: &str,
        options: &[&str],
    ) -> koru_store_wire::attributes::AttributeDefinition {
        koru_store_wire::attributes::AttributeDefinition {
            id: key.to_owned(),
            key: key.to_owned(),
            label: label.to_owned(),
            value_type: value_type.to_owned(),
            cardinality: "one".to_owned(),
            scope: "shared".to_owned(),
            system: key.starts_with("koru."),
            options: options.iter().map(|o| (*o).to_owned()).collect(),
            filterable: true,
            sortable: true,
            groupable: true,
        }
    }
    vec![
        def("koru.tag", "Tags", "multi_select", &[]),
        def("koru.color", "Color", "select", &["red", "teal"]),
        def("koru.due", "Due", "datetime_zoned", &[]),
        def(
            "koru.priority",
            "Priority",
            "select",
            &["low", "medium", "high", "urgent"],
        ),
        def("user.effort", "Effort", "number", &[]),
    ]
}

/// A surface whose scope tables have arrived, and nothing else set up.
fn surface_with_filters() -> LauncherSurface {
    let mut surface = LauncherSurface::new();
    surface.set_viewport(600.0, 400.0);
    surface.definitions = filters::digest(&a_scope_of_definitions());
    surface.scope_tables_requested = true;
    surface
}

/// Which rows the chooser is offering, as text.
fn offered(surface: &LauncherSurface) -> Vec<String> {
    match &surface.filter_context {
        Some(filters::Context::Key { .. }) => surface
            .filter_hits
            .iter()
            .map(|&i| surface.definitions[i].label.clone())
            .collect(),
        Some(filters::Context::Value { def, .. }) => {
            let def = &surface.definitions[*def];
            surface
                .filter_hits
                .iter()
                .map(|&i| def.options[i].clone())
                .collect()
        }
        None => Vec::new(),
    }
}

fn type_str(surface: &mut LauncherSurface, text: &str) {
    for ch in text.chars() {
        let s = ch.to_string();
        surface.edit_query(
            &Key::Character(s.clone().into()),
            Some(&s),
            ModifiersState::empty(),
        );
    }
}

// ------------------------------------------------- the `/due` calendar

/// Midnight of `day` in this machine's zone, as epoch milliseconds — the
/// bound the `datetime_zoned` half of a due window is compared against.
///
/// Written out here rather than read back from the surface, so the test
/// says *which* instant a calendar day means: the local midnight, not the
/// UTC one and not noon.
fn local_midnight_ms(day: chrono::NaiveDate) -> i64 {
    use chrono::TimeZone;
    chrono::Local
        .from_local_datetime(&day.and_time(chrono::NaiveTime::MIN))
        .single()
        .expect("no DST jump at midnight on the days used here")
        .timestamp_millis()
}

/// Put the open picker on a known day, so nothing here depends on when it
/// is run.
fn aim_at(surface: &mut LauncherSurface, day: chrono::NaiveDate) {
    surface
        .temporal
        .as_mut()
        .expect("the calendar is open")
        .grid
        .selected = day;
}

fn press(surface: &mut LauncherSurface, key: NamedKey) -> bool {
    surface.key(&Key::Named(key), None, ModifiersState::empty())
}

/// A surface inside the app's window, with everything on offer.
pub(crate) fn in_app(frame: LauncherFrame) -> LauncherSurface {
    let mut surface = LauncherSurface::new();
    surface.host_in_app(frame);
    surface.set_new_defaults(Some(NewDefaults {
        task_list: "Inbox".into(),
        shell: "PowerShell".into(),
        agent_terminal: Some("Claude".into()),
    }));
    match frame {
        LauncherFrame::NewTab => surface.set_viewport(1280.0, 800.0),
        LauncherFrame::Compact => surface.set_viewport(680.0, 500.0),
    }
    surface.clock = || {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 16)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    };
    surface
}

fn command_bar() -> LauncherSurface {
    in_app(LauncherFrame::Compact)
}

/// Something opened a while ago.
pub(crate) fn a_recent(
    kind: RecentKind,
    workspace: Option<WorkspaceId>,
    title: &str,
) -> RecentItem {
    RecentItem {
        kind,
        profile_id: ProfileId::new(),
        workspace_id: workspace,
        target_id: DocumentId::new().to_storage(),
        sub_id: None,
        opened_at_ms: 1,
        title: Some(title.into()),
    }
}

/// A host that knows one settings page.
pub(crate) struct Names;

impl LauncherHost for Names {
    fn settings(&self, query: &str) -> Vec<Place> {
        if !"appearance dark theme".contains(query) {
            return Vec::new();
        }
        vec![Place {
            id: "settings:appearance".into(),
            workspace: None,
            name: "Settings \u{b7} Appearance".into(),
            detail: "Settings".into(),
            glyph: icons::GEAR,
            face: None,
        }]
    }

    fn recent_name(&self, item: &RecentItem) -> Option<String> {
        (item.target_id == "appearance").then(|| "Appearance".into())
    }
}

/// `letter` with the keys the Launcher's chords hold.
fn chord(surface: &mut LauncherSurface, letter: &str) -> bool {
    surface.key(
        &Key::Character(letter.into()),
        Some(letter),
        koru_keys::VIEW,
    )
}

/// The middle of what does `press`, as the surface is drawn now.
fn middle_of(surface: &mut LauncherSurface, press: view::Press) -> (f32, f32) {
    surface.lay_out();
    let key = surface
        .key_of(press)
        .unwrap_or_else(|| panic!("{press:?} is not drawn"));
    let rect = surface.rect_of(key);
    (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
}

/// Whether anything on the surface does `press`.
fn is_drawn(surface: &mut LauncherSurface, press: view::Press) -> bool {
    surface.lay_out();
    surface.key_of(press).is_some()
}
