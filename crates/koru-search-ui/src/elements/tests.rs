// SPDX-License-Identifier: MPL-2.0

//! The tree in every state the surface has: laid out with nothing to
//! complain about, in every theme, saying to a screen reader what it shows.

use koru_draw::el::{FrameCx, Name, Role, SemNode, TextCache};
use koru_draw::geometry::Rect;
use koru_draw::inspect;
use koru_draw::text::TextEngine;
use koru_draw::theme::themes::{self, Contrast};
use koru_draw::theme::{Ink, Surface};
use koru_i18n::Lang;
use koru_store_core::ids::{DocumentId, ProfileId, WorkspaceId};
use koru_store_wire::search::{ListHit, MatchSpan, field};
use vello::Scene;
use vello::kurbo::Affine;

use super::*;
use crate::tests::{Names, a_node_id, a_recent, hit, in_app, set_query, with_catalog};
use crate::view::Press;
use crate::{LauncherFrame, LauncherSurface, NewDefaults, Pasted, RecentKind, Stop};

fn a_surface() -> LauncherSurface {
    let mut surface = LauncherSurface::new();
    with_catalog(&mut surface, ProfileId::new(), WorkspaceId::new());
    surface.set_viewport(680.0, 500.0);
    surface
}

/// The page in the app: pins, tiles, what was opened and searched.
fn home(frame: LauncherFrame) -> LauncherSurface {
    let mut surface = in_app(frame);
    let workspace = WorkspaceId::new();
    with_catalog(&mut surface, ProfileId::new(), workspace);
    surface.set_host(Box::new(Names));
    surface.set_pinned(&[("🐛 Bugs".into(), DocumentId::new(), workspace, true)]);
    let mut shell = a_recent(RecentKind::Shell, Some(workspace), "PowerShell");
    shell.sub_id = Some("D:\\build\\a\\rather\\long\\folder\\name".into());
    surface.recents = Some(vec![
        a_recent(RecentKind::Document, Some(workspace), "Scout State"),
        a_recent(RecentKind::Bot, None, "Weekly branch cleanup"),
        shell,
        a_recent(
            RecentKind::TaskList,
            Some(workspace),
            &"Launch plan ".repeat(20),
        ),
    ]);
    surface.recent_queries = vec![koru_api_client::RecentQuery {
        text: "roof".into(),
        used_at_ms: 1,
    }];
    surface
}

fn compact_home() -> LauncherSurface {
    home(LauncherFrame::Compact)
}

fn new_tab() -> LauncherSurface {
    home(LauncherFrame::NewTab)
}

fn pasted_picture() -> LauncherSurface {
    let mut surface = over_the_screen();
    surface.attach(crate::tests::pasted::a_picture());
    surface
}

fn pasted_file() -> LauncherSurface {
    let mut surface = over_the_screen();
    surface.attach(crate::tests::pasted::files(&["contract.pdf"]));
    surface
}

fn pasted_text() -> LauncherSurface {
    let mut surface = home(LauncherFrame::NewTab);
    surface.attach(Pasted::Text(crate::tests::pasted::LONG.into()));
    set_query(&mut surface, "send this round friday");
    surface
}

/// Nothing opened yet, no agent set up, and a list with a long name.
fn fresh() -> LauncherSurface {
    let mut surface = in_app(LauncherFrame::Compact);
    surface.recents = Some(Vec::new());
    surface.set_new_defaults(Some(NewDefaults {
        task_list: "Everything that is left to do".into(),
        shell: "PowerShell".into(),
        agent_terminal: None,
    }));
    surface
}

/// Typed in the app: a hit, a command, a settings page, and a task with a
/// date.
fn typed(frame: LauncherFrame, words: &str) -> LauncherSurface {
    let mut surface = home(frame);
    set_query(&mut surface, words);
    surface.match_offers();
    surface
}

fn new_tab_results() -> LauncherSurface {
    let mut surface = typed(LauncherFrame::NewTab, "new");
    surface.page.hits = vec![hit(ProfileId::new(), WorkspaceId::new(), &a_node_id())];
    surface
}

fn a_task_with_a_date() -> LauncherSurface {
    typed(LauncherFrame::Compact, "call the bank friday 15:30")
}

fn a_setting() -> LauncherSurface {
    typed(LauncherFrame::Compact, "dark")
}

fn offered_again() -> LauncherSurface {
    let mut surface = home(LauncherFrame::Compact);
    surface.last_query = "quarterly".into();
    surface.offer_last_query();
    surface.page.hits = vec![hit(ProfileId::new(), WorkspaceId::new(), &a_node_id())];
    surface
}

fn results() -> LauncherSurface {
    let mut surface = a_surface();
    set_query(&mut surface, "roof");
    let a_hit = || hit(ProfileId::new(), WorkspaceId::new(), &a_node_id());
    let mut inside = a_hit();
    inside.snippet = "repair the roof before winter, then ask for the second quote".into();
    inside.spans = vec![MatchSpan { start: 11, end: 15 }];
    let mut read = inside.clone();
    read.field = field::READ.into();
    read.page = Some(12);
    let mut picture = inside.clone();
    picture.field = field::READ.into();
    picture.kind = "image".into();
    picture.picture_name = Some("Site plan".into());
    let mut long = a_hit();
    long.field = field::TITLE.into();
    long.snippet = "Roof ".repeat(60);
    long.title = long.snippet.clone();
    long.breadcrumb = "A long place ".repeat(30);
    let mut list = a_hit();
    list.field = field::TASK_LIST.into();
    list.list = Some(ListHit {
        id: "list".into(),
        color: Some("teal".into()),
        path: vec!["House".into()],
    });
    surface.page.hits = vec![inside, read, picture, long, list];
    // The same result twice still has a key each.
    surface.page.hits.push(surface.page.hits[0].clone());
    surface.set_new_defaults(Some(NewDefaults {
        task_list: "Inbox".into(),
        shell: "PowerShell".into(),
        agent_terminal: None,
    }));
    surface
}

fn landing() -> LauncherSurface {
    let mut surface = a_surface();
    let workspace = WorkspaceId::new();
    surface.page.hits = vec![hit(ProfileId::new(), workspace, &a_node_id())];
    surface.recent_queries = vec![koru_api_client::RecentQuery {
        text: "roof".into(),
        used_at_ms: 1,
    }];
    surface.set_pinned(&[
        ("🐛 Bugs".into(), DocumentId::new(), workspace, true),
        ("Ideas".into(), DocumentId::new(), workspace, false),
    ]);
    surface
}

fn nothing_found() -> LauncherSurface {
    let mut surface = results();
    surface.page.hits.clear();
    surface
}

fn indexing() -> LauncherSurface {
    let mut surface = nothing_found();
    surface.page.updating_workspaces = vec![WorkspaceId::new().to_storage()];
    surface
}

fn unavailable() -> LauncherSurface {
    let mut surface = nothing_found();
    surface.set_availability_warning(Some("Koru's storage is not answering.".into()));
    surface
}

fn over_the_screen() -> LauncherSurface {
    let (mut surface, ids) = crate::tests::everywhere::everywhere();
    surface.recents = Some(vec![
        a_recent(RecentKind::Document, Some(ids[0]), "Scout State"),
        a_recent(RecentKind::Bot, Some(ids[1]), "Weekly branch cleanup"),
        a_recent(RecentKind::TaskList, Some(ids[0]), "Launch plan"),
    ]);
    surface
}

fn over_the_screen_with_results() -> LauncherSurface {
    let mut surface = over_the_screen();
    set_query(&mut surface, "growth");
    let (_, workspace) = surface.destination().expect("there is a workspace");
    surface.page.hits = vec![hit(ProfileId::new(), workspace, &a_node_id())];
    surface
}

fn choosing_where_new_things_go() -> LauncherSurface {
    let mut surface = over_the_screen();
    surface.lay_out();
    surface.open_menu(crate::SearchMenu::Destinations);
    surface
}

fn with_no_profile() -> LauncherSurface {
    let mut surface = over_the_screen();
    surface.catalog = crate::Catalog::for_test(Vec::new(), Vec::new());
    surface.selected_profile = None;
    surface
}

fn saving() -> LauncherSurface {
    let (mut surface, _) = crate::tests::everywhere::everywhere();
    set_query(&mut surface, "Signed vendor copy");
    crate::tests::pending::saving(&mut surface);
    surface
}

fn saved() -> LauncherSurface {
    let (mut surface, _) = crate::tests::everywhere::everywhere();
    surface.set_progress(Some(crate::Progress::Said {
        glyph: koru_draw::icons::CHECK,
        words: "Saved to Week 49".into(),
    }));
    surface
}

type State = (&'static str, fn() -> LauncherSurface);
const STATES: [State; 23] = [
    ("pasted picture", pasted_picture),
    ("pasted file", pasted_file),
    ("pasted text with a note", pasted_text),
    ("empty", a_surface),
    ("landing", landing),
    ("results", results),
    ("nothing found", nothing_found),
    ("indexing", indexing),
    ("unavailable", unavailable),
    ("home", compact_home),
    ("new tab", new_tab),
    ("fresh", fresh),
    ("new tab results", new_tab_results),
    ("task with a date", a_task_with_a_date),
    ("a setting", a_setting),
    ("offered again", offered_again),
    ("everywhere", over_the_screen),
    ("everywhere results", over_the_screen_with_results),
    ("where new things go", choosing_where_new_things_go),
    ("no profile", with_no_profile),
    ("not sent", crate::tests::pending::with_not_sent),
    ("saving", saving),
    ("saved", saved),
];

/// **No element is asked for something its frame cannot give**, whatever the
/// state, the language and the window.
#[test]
fn every_state_lays_out_without_a_diagnostic() {
    for (state, make) in STATES {
        for lang in Lang::ALL {
            koru_i18n::with_current(lang, || {
                let mut surface = make();
                for size in [(680.0, 500.0), (420.0, 260.0), (1200.0, 900.0)] {
                    surface.set_viewport(size.0, size.1);
                    let frame = &surface.lay_out().frame;
                    assert!(
                        frame.diagnostics.is_empty(),
                        "{state}, {}, {size:?}: {:?}",
                        lang.tag(),
                        frame.diagnostics
                    );
                }
            });
        }
    }
}

/// **Nothing spills out of a row**: its words end where its place begins, and
/// its place inside the row.
#[test]
fn a_rows_words_stay_inside_it_and_apart() {
    let mut surface = results();
    for width in [420.0, 680.0, 1200.0] {
        surface.set_viewport(width, 500.0);
        let frame = &surface.lay_out().frame;
        let rows: Vec<Rect> = frame.named(ROW).map(|node| node.rect).collect();
        for name in ["Row title", "Row excerpt", "Row place"] {
            for node in frame.named(name) {
                let row = rows
                    .iter()
                    .find(|row| row.contains(node.rect.x + 0.5, node.rect.y + 1.0))
                    .unwrap_or_else(|| panic!("{name} {:?} is outside every row", node.rect));
                assert!(node.rect.x + node.rect.w <= row.x + row.w + 0.5, "{name}");
            }
        }
    }
}

/// **Light, Dark, Sepia, Slate, and each in high contrast**: the tree resolves
/// and paints in all of them, and a row's words can be read on its ground, on
/// its plate and on the footer.
#[test]
fn every_theme_and_contrast_draws_every_state_legibly() {
    let mut engine = TextEngine::new();
    for theme in themes::registered() {
        for contrast in Contrast::ALL {
            let cx = FrameCx::new(theme, contrast);
            for (state, make) in STATES {
                let mut surface = make();
                let tree = surface.lay_out().tree;
                let area = Rect::new(0.0, 0.0, 680.0, 500.0);
                let frame = tree.layout(&mut engine, &mut TextCache::default(), area, cx);
                assert!(frame.diagnostics.is_empty(), "{state}");
                frame.paint(&tree, &mut Scene::new(), Affine::IDENTITY, &mut engine);
            }
            let palette = cx.palette();
            for ink in [Ink::Primary, Ink::Secondary] {
                for ground in [palette.bg, cx.surface(Surface::Raised)] {
                    if let Some(ratio) = inspect::contrast(ink.of(palette), ground) {
                        assert!(ratio >= 4.5, "{ink:?} at {ratio} in {contrast:?}");
                    }
                }
            }
        }
    }
}

fn flat(nodes: Vec<SemNode>) -> Vec<SemNode> {
    nodes
        .into_iter()
        .flat_map(|mut node| {
            let children = std::mem::take(&mut node.children);
            std::iter::once(node).chain(flat(children))
        })
        .collect()
}

fn spoken(surface: &mut LauncherSurface, role: Role) -> Vec<String> {
    surface.lay_out();
    flat(surface.semantics())
        .into_iter()
        .filter(|node| node.role == role)
        .map(|node| match node.name {
            Some(Name::Text(words)) => words,
            Some(Name::Key(key)) => koru_i18n::t(koru_i18n::current(), key).to_owned(),
            None => String::new(),
        })
        .collect()
}

/// **Empty ↔ results ↔ nothing found.** What a state no longer shows is gone
/// from the accessibility tree with it: no row of a list that is not there is
/// left behind to be read out or pressed.
#[test]
fn a_state_leaves_nothing_of_the_one_before_for_a_screen_reader() {
    let mut surface = landing();
    let before = spoken(&mut surface, Role::ListItem);
    assert_eq!(before.len(), 2, "one opened, one searched");
    assert!(spoken(&mut surface, Role::Button).contains(&"🐛 Bugs".to_owned()));

    set_query(&mut surface, "roof");
    surface.page.hits = results().page.hits;
    let found = spoken(&mut surface, Role::ListItem);
    assert_eq!(found.len(), 6);
    assert_eq!(found[0], surface.result_accessible_name(0).unwrap());
    let buttons = spoken(&mut surface, Role::Button);
    assert!(!buttons.contains(&"🐛 Bugs".to_owned()));

    surface.page.hits.clear();
    let verdict = spoken(&mut surface, Role::ListItem);
    assert_eq!(verdict.len(), 1, "the verdict alone: {verdict:?}");
    assert!(verdict[0].contains("roof"), "{verdict:?}");

    surface.query.set_text(&mut surface.engine, "");
    assert_eq!(
        spoken(&mut surface, Role::ListItem),
        vec!["roof".to_owned()]
    );
}

/// **A long list is whole for a reader and cheap to draw**: every row keeps
/// its key and its name, and only those in sight are set in type.
#[test]
fn rows_out_of_sight_keep_their_names_and_are_not_set_in_type() {
    let mut surface = results();
    let one = surface.page.hits[0].clone();
    surface.page.hits = vec![one; 200];
    surface.lay_out();
    assert_eq!(spoken(&mut surface, Role::ListItem).len(), 203);
    let set = surface.lay_out().frame.named("Row title").count();
    assert!((10..40).contains(&set), "{set} rows set in type");

    surface.selected = Some(Stop::Hit(150));
    surface.reveal_selected();
    surface.lay_out();
    let key = surface.key_of(Press::Stop(Stop::Hit(150))).unwrap();
    let row = surface.rect_of(key);
    let body = surface.rect_of(BODY_KEY);
    assert!(row.y >= body.y && row.y + row.h <= body.y + body.h);
    let frame = &surface.lay_out().frame;
    assert!(
        frame
            .named("Row title")
            .any(|title| row.contains(title.rect.x + 1.0, title.rect.y + 1.0)),
        "the row scrolled to has its words"
    );
}

/// **An older answer's rows are there to look at, not to press**, and say so.
#[test]
fn rows_waiting_for_a_newer_answer_are_disabled() {
    let mut surface = results();
    surface.set_replacing(Some(9));
    surface.lay_out();
    let rows: Vec<SemNode> = flat(surface.semantics())
        .into_iter()
        .filter(|node| node.role == Role::ListItem)
        .collect();
    assert!(rows[..6].iter().all(|row| row.disabled));
    let key = surface.key_of(Press::Stop(Stop::Hit(0))).unwrap();
    let rect = surface.rect_of(key);
    surface.mouse_down(rect.x + 40.0, rect.y + 10.0, false);
    assert!(surface.take_target().is_none());
}

#[test]
fn the_footer_names_the_workspace_new_things_go_to() {
    let mut surface = over_the_screen();
    let buttons = spoken(&mut surface, Role::Button);
    assert!(
        buttons
            .iter()
            .any(|name| name == "New items go to Personal"),
        "{buttons:?}"
    );
}

/// The Agent holds its overlay behind a lock its other threads take.
#[test]
fn the_surface_can_be_held_by_a_host_with_threads() {
    fn sendable<T: Send>() {}
    sendable::<LauncherSurface>();
}

/// Every state as a picture, for a person to look at: raw RGBA files in
/// `target/launcher-preview`. Needs a GPU, so it runs only when asked.
#[test]
#[ignore = "draws pictures for a person to look at"]
fn preview() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = root.join("../../target/launcher-preview");
    std::fs::create_dir_all(&folder).unwrap();
    let mut gpu = vello::util::RenderContext::new();
    for (state, make) in STATES {
        let mut surface = make();
        surface.lay_out();
        let mut scene = Scene::new();
        let (w, h) = surface.viewport;
        surface.draw(&mut scene, Affine::scale(2.0), true, (0.0, 0.0));
        let ground = koru_draw::theme::p().bg;
        let (w, h) = (w as u32 * 2, h as u32 * 2);
        let pixels = koru_window::offscreen::raster(&mut gpu, &scene, w, h, ground).unwrap();
        let name = format!("{}-{w}x{h}.rgba", state.replace(' ', "-"));
        std::fs::write(folder.join(name), pixels.bytes).unwrap();
    }
}
