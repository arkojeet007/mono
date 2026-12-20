// SPDX-License-Identifier: MPL-2.0

//! What the typed words can become, the host's own places, commands and
//! settings, and the last search offered again.

use super::*;
use crate::view::Press;

fn create(surface: &mut LauncherSurface) -> Option<(Create, Disposition)> {
    match surface.take_action()? {
        LauncherAction::Create {
            create,
            disposition,
        } => Some((create, disposition)),
        other => panic!("{other:?} is nothing made from the words"),
    }
}

fn a_task(title: &str) -> Create {
    Create::Task {
        title: title.into(),
        due: None,
    }
}

fn a_place(name: &str, workspace: Option<WorkspaceId>) -> Place {
    Place {
        id: format!("place:{name}"),
        workspace,
        name: name.into(),
        detail: "Running".into(),
        glyph: 'a',
        face: None,
    }
}

// -------------------------------------------------- what the words can become

/// **A host that offers nothing new sees no Create group**: the Agent's
/// overlay is that host.
#[test]
fn a_host_with_no_defaults_draws_no_create_group() {
    let mut surface = LauncherSurface::new();
    surface.set_viewport(640.0, 400.0);
    set_query(&mut surface, "fix login");
    assert!(!surface.create_shown());
    assert!(!is_drawn(&mut surface, Press::Stop(Stop::Create(0))));
    // Nothing above the (empty) hits to climb onto.
    assert!(!press(&mut surface, NamedKey::ArrowUp));
    assert_eq!(surface.current_stop(), None);
    press(&mut surface, NamedKey::Enter);
    assert_eq!(surface.take_action(), None);
}

/// **What was found comes first, then what the words can become**, and the
/// arrows walk both as one column.
#[test]
fn create_rows_follow_the_results_and_the_arrows_walk_both() {
    let mut surface = command_bar();
    assert!(!surface.create_shown(), "nothing typed: no group");
    set_query(&mut surface, "fix login");
    let (profile, workspace) = (ProfileId::new(), WorkspaceId::new());
    surface.page.hits = vec![
        hit(profile, workspace, &a_node_id()),
        hit(profile, workspace, &a_node_id()),
    ];
    let (_, last_hit) = middle_of(&mut surface, Press::Stop(Stop::Hit(1)));
    let (_, first_create) = middle_of(&mut surface, Press::Stop(Stop::Create(0)));
    assert!(last_hit < first_create);

    assert_eq!(surface.current_stop(), Some(Stop::Hit(0)));
    for expected in [
        Stop::Hit(1),
        Stop::Create(0),
        Stop::Create(1),
        Stop::Create(2),
    ] {
        assert!(press(&mut surface, NamedKey::ArrowDown));
        assert_eq!(surface.current_stop(), Some(expected));
    }
    assert!(!press(&mut surface, NamedKey::ArrowDown), "the end holds");
    assert!(press(&mut surface, NamedKey::ArrowUp));
    assert_eq!(surface.current_stop(), Some(Stop::Create(1)));
}

/// **Nothing found: `↵` makes the first thing the words can become**, and the
/// modifiers say where it opens, as for a result.
#[test]
fn with_nothing_found_the_first_create_row_is_chosen_already() {
    let mut surface = command_bar();
    set_query(&mut surface, "fix login");
    assert_eq!(surface.current_stop(), Some(Stop::Create(0)));
    assert!(press(&mut surface, NamedKey::ArrowDown));
    assert!(press(&mut surface, NamedKey::Enter));
    assert_eq!(
        create(&mut surface),
        Some((
            Create::Document {
                title: "fix login".into()
            },
            Disposition::CurrentWindow
        ))
    );
    assert_eq!(create(&mut surface), None, "taken once");

    // Typing again puts the keyboard back at the top.
    type_str(&mut surface, "!");
    assert_eq!(surface.current_stop(), Some(Stop::Create(0)));
    assert_eq!(surface.query.raw_text(), "fix login!");
    for (mods, disposition) in [
        (ModifiersState::CONTROL, Disposition::NewWindow),
        (ModifiersState::SHIFT, Disposition::Split),
    ] {
        assert!(surface.key(&Key::Named(NamedKey::Enter), None, mods));
        assert_eq!(
            create(&mut surface),
            Some((a_task("fix login!"), disposition))
        );
    }
}

/// A click lands on the row under it, and the pointer over one hovers it.
#[test]
fn a_click_on_a_create_row_asks_for_it() {
    let mut surface = command_bar();
    set_query(&mut surface, "fix");
    let (x, y) = middle_of(&mut surface, Press::Stop(Stop::Create(2)));
    assert!(surface.mouse_move(x, y));
    assert_eq!(surface.hot, surface.key_of(Press::Stop(Stop::Create(2))));
    assert!(surface.mouse_down(x, y, false));
    assert_eq!(
        create(&mut surface).map(|(create, _)| create),
        Some(Create::Ask { text: "fix".into() })
    );
    // Above the rows are words, which are not a choice.
    assert!(!surface.mouse_down(40.0, HEADER_H + 14.0, false));
}

/// **A date at the end of the words is the task's, and only the task's**: the
/// other rows keep the words whole.
#[test]
fn a_date_at_the_end_is_taken_by_the_task_and_shown_on_it() {
    let mut surface = command_bar();
    for (typed, title, shown) in [
        ("call the bank tomorrow", "call the bank", "Tomorrow"),
        ("call the bank friday 15:30", "call the bank", "15:30"),
        ("call the bank today", "call the bank", "Today"),
    ] {
        set_query(&mut surface, typed);
        let rows = surface.create_rows();
        let Create::Task { title: named, due } = &rows[0].create else {
            panic!("the first row is the task's");
        };
        assert_eq!(named, title);
        assert!(due.is_some());
        let chip = rows[0].due.as_deref().unwrap();
        assert!(chip.contains(shown), "{typed}: {chip}");
        assert_eq!(
            rows[1].create,
            Create::Document {
                title: typed.into()
            }
        );
    }
    set_query(&mut surface, "call the bank");
    assert_eq!(surface.create_rows()[0].due, None);
}

/// **Chords take the typed words with them**, and do what the row that shows
/// them does.
#[test]
fn a_chord_makes_its_thing_from_the_typed_words() {
    let mut surface = command_bar();
    type_str(&mut surface, "fix login");
    chord(&mut surface, "d");
    assert_eq!(
        create(&mut surface).map(|(create, _)| create),
        Some(Create::Document {
            title: "fix login".into()
        })
    );
    chord(&mut surface, "t");
    assert_eq!(
        create(&mut surface).map(|(create, _)| create),
        Some(a_task("fix login"))
    );
    chord(&mut surface, "c");
    let asked = create(&mut surface).map(|(create, _)| create);
    assert_eq!(asked, Some(surface.create_rows()[2].create.clone()));
    assert_eq!(
        asked,
        Some(Create::Ask {
            text: "fix login".into()
        })
    );
}

// ------------------------------------------ places, commands and settings

/// **What is running or standing comes before what was found, commands and
/// settings after it**, and `↵` is on the first of them all.
#[test]
fn places_lead_the_results_and_settings_follow_them() {
    let mut surface = command_bar();
    surface.set_host(Box::new(Names));
    surface.set_places(vec![a_place("Dark matter build", None)]);
    type_str(&mut surface, "dark");
    surface.pending_replace = None;
    surface.page.hits = vec![hit(ProfileId::new(), WorkspaceId::new(), &a_node_id())];
    let mut heights = Vec::new();
    for stop in [Stop::Leading(0), Stop::Hit(0), Stop::Trailing(0)] {
        heights.push(middle_of(&mut surface, Press::Stop(stop)).1);
    }
    assert!(heights.is_sorted(), "{heights:?}");
    assert_eq!(surface.current_stop(), Some(Stop::Leading(0)));
    surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::SHIFT);
    assert_eq!(
        surface.take_target(),
        Some(Target::Place {
            id: "place:Dark matter build".into(),
            disposition: Disposition::Split,
        })
    );
}

/// A place belongs to its workspace; one that names none is offered anywhere.
#[test]
fn a_place_is_offered_where_it_belongs() {
    let (profile, here) = (ProfileId::new(), WorkspaceId::new());
    let mut surface = LauncherSurface::for_workspace(profile, here, "Roadmap".into());
    surface.set_places(vec![
        a_place("Build here", Some(here)),
        a_place("Build elsewhere", Some(WorkspaceId::new())),
        a_place("Build anywhere", None),
    ]);
    type_str(&mut surface, "build");
    let names = |surface: &LauncherSurface| -> Vec<String> {
        surface
            .leading
            .iter()
            .map(|offered| match offered {
                Offered::Place(place) => place.name.clone(),
                Offered::Command(command) => format!("{command:?}"),
            })
            .collect()
    };
    assert_eq!(names(&surface), ["Build here", "Build anywhere"]);
    surface.scope = SearchScope::Global;
    surface.match_offers();
    assert_eq!(names(&surface).len(), 3);
}

/// **A command found is found**: it is what `↵` does, and the surface does not
/// also say that nothing was found.
#[test]
fn a_command_alone_is_an_answer() {
    let mut surface = command_bar();
    type_str(&mut surface, "import");
    surface.pending_replace = None;
    assert_eq!(surface.current_stop(), Some(Stop::Trailing(0)));
    assert!(surface.lay_out().frame.rect_of("Message").is_none());
    press(&mut surface, NamedKey::Enter);
    assert_eq!(
        surface.take_action(),
        Some(LauncherAction::Command {
            command: Command::Import,
            disposition: Disposition::CurrentWindow,
        })
    );
}

/// Places and settings are in memory: they answer while the Store does not.
#[test]
fn places_and_settings_answer_without_the_store() {
    let mut surface = command_bar();
    surface.set_host(Box::new(Names));
    surface.set_availability_warning(Some("Not answering.".into()));
    type_str(&mut surface, "theme");
    assert!(is_drawn(&mut surface, Press::Stop(Stop::Trailing(0))));
    press(&mut surface, NamedKey::Enter);
    assert!(matches!(
        surface.take_target(),
        Some(Target::Place { id, .. }) if id == "settings:appearance"
    ));
}

// --------------------------------------------- the last search, offered again

fn reopened(words: &str) -> LauncherSurface {
    let mut surface = command_bar();
    type_str(&mut surface, words);
    surface.resume();
    surface
}

/// **Reopening offers the last search, selected**: a letter replaces it.
#[test]
fn reopening_selects_the_last_search_and_typing_replaces_it() {
    let mut surface = reopened("quarterly");
    assert_eq!(surface.query.raw_text(), "quarterly");
    assert_eq!(surface.field_state(), SearchFieldState::Remembered);
    type_str(&mut surface, "b");
    assert_eq!(surface.query.raw_text(), "b");
    assert_eq!(surface.field_state(), SearchFieldState::Typed);
}

/// An arrow goes on with it instead.
#[test]
fn moving_the_caret_continues_the_last_search() {
    let mut surface = reopened("quarterly");
    press(&mut surface, NamedKey::ArrowRight);
    assert_eq!(surface.field_state(), SearchFieldState::Typed);
    type_str(&mut surface, " plan");
    assert_eq!(surface.query.raw_text(), "quarterly plan");
}

/// **Nobody typed it this time, so nothing is made from it**: no Create row,
/// and a chord starts an empty thing.
#[test]
fn the_search_offered_again_names_nothing_new() {
    let mut surface = reopened("quarterly");
    assert!(!surface.create_shown());
    chord(&mut surface, "d");
    assert_eq!(
        surface.take_action(),
        Some(LauncherAction::New {
            item: NewItem::Document,
            words: None,
            disposition: Disposition::CurrentWindow,
        })
    );
}

/// **Clearing forgets nothing**, with Esc or a letter at a time.
#[test]
fn clearing_the_field_keeps_the_last_search() {
    let mut surface = command_bar();
    type_str(&mut surface, "quarterly");
    press(&mut surface, NamedKey::Escape);
    assert!(surface.query.is_empty());
    assert!(
        surface.take_window_request().is_none(),
        "one step at a time"
    );
    surface.resume();
    assert_eq!(surface.query.raw_text(), "quarterly");

    press(&mut surface, NamedKey::End);
    for _ in 0.."quarterly".len() {
        press(&mut surface, NamedKey::Backspace);
    }
    assert!(surface.query.is_empty());
    surface.resume();
    assert_eq!(surface.query.raw_text(), "quarterly");
}

/// **What became a task was no search**: the one before it is offered again.
#[test]
fn words_that_became_something_are_not_offered_again() {
    let mut surface = command_bar();
    type_str(&mut surface, "quarterly");
    press(&mut surface, NamedKey::Escape);
    type_str(&mut surface, "buy milk");
    press(&mut surface, NamedKey::Enter);
    assert_eq!(
        create(&mut surface).map(|(create, _)| create),
        Some(a_task("buy milk"))
    );
    surface.resume();
    assert_eq!(surface.query.raw_text(), "quarterly");
}

/// A new tab is a new start, whatever was searched for before.
#[test]
fn a_new_tab_never_offers_the_last_search() {
    let mut surface = reopened("quarterly");
    surface.host_in_app(LauncherFrame::NewTab);
    assert!(surface.query.is_empty());
    assert_eq!(surface.current_stop(), Some(Stop::New(NewItem::Document)));
}
