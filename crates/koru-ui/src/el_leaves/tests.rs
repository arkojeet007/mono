// SPDX-License-Identifier: MPL-2.0

use super::*;
use chrono::NaiveDate;
use koru_draw::el::{self, El, Key, TextCache};
use koru_draw::icons;
use koru_draw::theme;

fn engine() -> TextEngine {
    TextEngine::new()
}

/// Lay `tree` out in a 300 × 400 area and paint it, as a host does.
fn place(engine: &mut TextEngine, tree: &El) -> el::Frame {
    let frame = tree.layout(
        engine,
        &mut TextCache::default(),
        Rect::new(20.0, 10.0, 300.0, 400.0),
        FrameCx::root(),
    );
    frame.paint(tree, &mut Scene::new(), Affine::IDENTITY, engine);
    frame
}

fn column(child: El) -> El {
    el::col("column").child(child)
}

fn input(engine: &mut TextEngine, focused: bool) -> TextInputLeaf {
    TextInputLeaf {
        input: Rc::new(RefCell::new(TextInput::new(engine, theme::role::row()))),
        style: InputStyle::search(),
        placeholder: "Search".into(),
        focused,
        height: 32.0,
    }
}

/// A field fills its row and keeps its height, with the caret in it or not.
#[test]
fn a_field_takes_the_width_it_is_given() {
    let engine = &mut engine();
    for focused in [false, true] {
        let leaf = input(engine, focused);
        assert_eq!(leaf.measure(Some(240.0)), (240.0, 32.0));
        let tree = column(el::row("row").child(el::leaf("field", leaf).decorative().fill()));
        let at = place(engine, &tree).rect_of("field").unwrap();
        assert_eq!((at.w, at.h), (300.0, 32.0));
    }
}

/// What the host types is what the leaf draws: there is one field, not two.
#[test]
fn the_host_and_the_leaf_share_one_field() {
    let engine = &mut engine();
    let leaf = input(engine, true);
    let host = leaf.input.clone();
    host.borrow_mut().set_text(engine, "milk");
    assert_eq!(leaf.input.borrow().value(), "milk");
}

#[test]
fn a_switch_and_a_chip_keep_their_own_size() {
    let engine = &mut engine();
    let toggle = Toggle::new(true).icon(icons::CLOUD);
    let chip = KeyChipLeaf::new(engine, "Ctrl+K");
    let chip_w = KeyChip::width(engine, "Ctrl+K");
    let tree = column(el::row("row").items_center().children([
        el::leaf("toggle", ToggleLeaf { toggle, rtl: false }).decorative(),
        el::leaf("chip", chip).decorative(),
    ]));
    let frame = place(engine, &tree);
    let (toggle_at, chip_at) = (
        frame.rect_of("toggle").unwrap(),
        frame.rect_of("chip").unwrap(),
    );
    assert_eq!((toggle_at.w, toggle_at.h), (toggle.width(), Toggle::H));
    assert!((chip_at.w - chip_w).abs() < 0.01 && chip_at.h == KeyChip::H);
}

/// A day is pressed where the tree drew it, with a phrase box above the month
/// or without one.
#[test]
fn a_day_is_pressed_where_it_is_drawn() {
    let engine = &mut engine();
    let day = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
    let now = day.and_hms_opt(9, 0, 0).unwrap();
    for grid in [
        DateGrid::bare(day),
        DateGrid::with_phrase_field(engine, day, now, true),
    ] {
        let size = grid.size();
        let grid = Rc::new(RefCell::new(grid));
        let key = Key::surface("test", "grid");
        let leaf = DateGridLeaf {
            grid: grid.clone(),
            clear_hovered: false,
        };
        let tree = column(
            el::row("row").child(
                el::leaf("grid", leaf)
                    .semantic()
                    .id(key)
                    .semantics(el::Role::Group)
                    .name_text("Due date")
                    .action(el::Action::Click)
                    .hit(),
            ),
        );
        let frame = place(engine, &tree);
        let at = frame.rect_of("grid").unwrap();
        assert_eq!((at.w, at.h), size);
        let cell = date_grid::cell_rect(day, 24);
        let (x, y) = (
            at.x + cell.x + cell.w * 0.5,
            at.y + grid.borrow().band() + cell.y + cell.h * 0.5,
        );
        assert_eq!(frame.hit_at(x, y), Some(key));
        assert_eq!(
            grid.borrow().click(x - at.x, y - at.y),
            date_grid::Pick::Day(NaiveDate::from_ymd_opt(2026, 12, 24).unwrap())
        );
    }
}
