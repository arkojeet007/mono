// SPDX-License-Identifier: MPL-2.0

//! The `/due` calendar.

use super::*;

/// **Choosing a temporal key opens the calendar.** A temporal key is
/// offered — hiding Due would be a lie about what the box can filter on —
/// and choosing it moves the caret into the value, which is what a temporal
/// value *is*: the picker.
#[test]
fn choosing_a_temporal_key_opens_the_calendar() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/due");
    assert_eq!(offered(&surface), ["Due"]);
    surface.activate_popover_row(0);
    assert_eq!(surface.query.raw_text(), "/due ");
    assert_eq!(surface.menu, SearchMenu::Filters);
    assert!(surface.temporal.is_some(), "the calendar is showing");
    assert_eq!(
        surface.menu_selected, None,
        "the picker keeps its own highlight, so the results list keeps its own"
    );

    // And typing it by hand reaches the same picker: one path, from the
    // caret, rather than one for the chooser and one for the keyboard.
    let mut typed = surface_with_filters();
    type_str(&mut typed, "/due ");
    assert!(typed.temporal.is_some());
}

/// **The whole gesture.** A day names itself, the step asks which side, and
/// the answer lands in the box as text that parses back into the filter it
/// came from — over both kinds a due may be stored as, with a bound written
/// for each column.
#[test]
fn a_chosen_date_raises_the_step_and_the_filter_reaches_the_query() {
    use koru_store_wire::search::AttrOp;
    let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 10).unwrap();
    let mut surface = surface_with_filters();
    type_str(&mut surface, "quarterly /due ");
    aim_at(&mut surface, day);
    surface.selected = Some(Stop::Hit(2));

    assert!(press(&mut surface, NamedKey::Enter));
    assert!(
        surface.temporal.is_some(),
        "a date alone is not a filter: the step is asking which side"
    );
    assert_eq!(
        surface.query.raw_text(),
        "quarterly /due ",
        "and nothing is written until it is answered"
    );

    assert!(press(&mut surface, NamedKey::ArrowDown));
    assert_eq!(
        surface.selected,
        Some(Stop::Hit(2)),
        "the hit under Enter did not move while the picker owned the keyboard"
    );
    assert!(press(&mut surface, NamedKey::Enter));
    assert_eq!(surface.query.raw_text(), "quarterly /due:after 2026-09-10 ");
    assert_eq!(surface.menu, SearchMenu::None);
    assert!(surface.temporal.is_none());

    let query = surface.search_query(0);
    assert_eq!(query.text, "quarterly", "the filter is not a search term");
    assert_eq!(query.attributes.len(), 1);
    let filter = &query.attributes[0];
    assert_eq!(filter.key, "koru.due");
    assert_eq!(filter.op, AttrOp::After);
    assert_eq!(filter.values, ["2026-09-10"]);
    assert_eq!(filter.kinds, ["date", "datetime_zoned"]);
    assert_eq!(
        filter.numeric_values,
        [local_midnight_ms(day).to_string()],
        "the instant half of the window has its own bound, or it drops out"
    );
}

/// **`/due:after` skips the step**, because the side is already named and
/// asking again would be asking a question that has an answer.
#[test]
fn a_named_qualifier_commits_on_the_date() {
    use koru_store_wire::search::AttrOp;
    for (qualifier, op) in [("before", AttrOp::Before), ("after", AttrOp::After)] {
        let mut surface = surface_with_filters();
        type_str(&mut surface, &format!("/due:{qualifier} "));
        assert!(
            surface.temporal.is_some(),
            "the calendar opened on {qualifier}"
        );
        aim_at(
            &mut surface,
            chrono::NaiveDate::from_ymd_opt(2026, 9, 10).unwrap(),
        );

        assert!(press(&mut surface, NamedKey::Enter));
        assert_eq!(
            surface.query.raw_text(),
            format!("/due:{qualifier} 2026-09-10 ")
        );
        assert!(surface.temporal.is_none(), "no step was raised");
        assert_eq!(surface.search_query(0).attributes[0].op, op);
    }
}

/// **The half-open boundary, from the surface's side**: the same day
/// answers two different questions, and the two ops are the two halves of a
/// partition — `After` is `>=` and takes the edge, `Before` is `<` and does
/// not. What the store then does with them is pinned in `koru-search`.
#[test]
fn the_two_sides_of_one_day_are_a_partition() {
    use koru_store_wire::search::AttrOp;
    let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 10).unwrap();
    let mut bounds = Vec::new();
    for row in [0usize, 1] {
        let mut surface = surface_with_filters();
        type_str(&mut surface, "/due ");
        aim_at(&mut surface, day);
        press(&mut surface, NamedKey::Enter);
        for _ in 0..row {
            press(&mut surface, NamedKey::ArrowDown);
        }
        press(&mut surface, NamedKey::Enter);
        let filter = surface.search_query(0).attributes.remove(0);
        bounds.push((filter.op, filter.values.clone(), filter.numeric_values));
    }
    assert_eq!(
        bounds[0].0,
        AttrOp::Before,
        "the first row excludes the edge"
    );
    assert_eq!(bounds[1].0, AttrOp::After, "the second includes it");
    assert_eq!(
        bounds[0].1, bounds[1].1,
        "one day, two questions — the bound is the same edge"
    );
    assert_eq!(bounds[0].2, bounds[1].2);
}

/// **Within 24 hours is a half-open `Between`** whose two bounds are a day
/// apart in both columns.
#[test]
fn within_24_hours_is_a_half_open_pair() {
    use koru_store_wire::search::AttrOp;
    let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 10).unwrap();
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/due ");
    aim_at(&mut surface, day);
    press(&mut surface, NamedKey::Enter);
    press(&mut surface, NamedKey::ArrowDown);
    press(&mut surface, NamedKey::ArrowDown);
    press(&mut surface, NamedKey::Enter);
    assert_eq!(
        surface.query.raw_text(),
        "/due:between 2026-09-10..2026-09-11 "
    );

    let filter = surface.search_query(0).attributes.remove(0);
    assert_eq!(filter.op, AttrOp::Between);
    assert_eq!(filter.values, ["2026-09-10", "2026-09-11"]);
    let ms: Vec<i64> = filter
        .numeric_values
        .iter()
        .map(|value| value.parse().expect("epoch milliseconds"))
        .collect();
    assert_eq!(ms.len(), 2);
    assert_eq!(
        ms[1] - ms[0],
        24 * 60 * 60 * 1000,
        "twenty-four hours, and September carries no transition anywhere"
    );
}

/// **A date being spelled by hand keeps the keyboard.** The calendar takes
/// every key while it is up, so it opens over an *empty* value and only
/// there — otherwise typing `2026-09-10` after `/due:before ` would land in
/// the picker's phrase box instead of the query, and clicking back into a
/// filter to correct it would cover the thing being corrected.
#[test]
fn a_hand_spelled_date_is_not_interrupted_by_the_calendar() {
    use koru_store_wire::search::AttrOp;
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/due:before ");
    assert!(surface.temporal.is_some(), "an empty value is the calendar");

    // Escape hands the box back, and what is typed then stays in it.
    assert!(press(&mut surface, NamedKey::Escape));
    type_str(&mut surface, "2026-09-10");
    assert_eq!(surface.query.raw_text(), "/due:before 2026-09-10");
    assert!(
        surface.temporal.is_none(),
        "and the calendar does not reopen over what is being typed"
    );
    assert!(
        surface.filter_is_hint(),
        "it says what it wants instead, the way a number's field does"
    );

    let query = surface.search_query(0);
    assert_eq!(query.attributes[0].op, AttrOp::Before);
    assert_eq!(query.attributes[0].values, ["2026-09-10"]);
    assert_eq!(
        query.attributes[0].numeric_values,
        [local_midnight_ms(chrono::NaiveDate::from_ymd_opt(2026, 9, 10).unwrap()).to_string()],
        "a hand-spelled bound gets its instant copy too — the box is the model"
    );
}

/// **Escape closes the calendar and writes nothing**, and so does a press
/// outside it — the same dismissal the rest of this surface has.
#[test]
fn escape_closes_the_calendar_and_changes_no_text() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/due ");
    assert!(press(&mut surface, NamedKey::Escape));
    assert_eq!(surface.query.raw_text(), "/due ");
    assert_eq!(surface.menu, SearchMenu::None);
    assert!(surface.temporal.is_none());

    let mut surface = surface_with_filters();
    type_str(&mut surface, "/due ");
    surface.mouse_down(20.0, 380.0, false);
    assert_eq!(surface.query.raw_text(), "/due ");
    assert!(surface.temporal.is_none());
}

/// The panel's rect is settled when the calendar opens and **does not
/// change when the step slides in** — that is what makes the slide
/// content-only, and what stops the popover jumping under the pointer
/// halfway through the gesture.
#[test]
fn the_step_does_not_resize_the_panel() {
    let mut surface = surface_with_filters();
    type_str(&mut surface, "/due ");
    let before = surface.popover().expect("the calendar").rect;
    press(&mut surface, NamedKey::Enter);
    let after = surface.popover().expect("the step").rect;
    assert_eq!(before.x, after.x);
    assert_eq!(before.y, after.y);
    assert_eq!(before.w, after.w);
    assert_eq!(before.h, after.h);
}
