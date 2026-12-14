// SPDX-License-Identifier: MPL-2.0
use super::*;

fn spec<'a>(actions: &'a [(Part, String, bool)], busy: bool, previous: bool) -> Spec<'a> {
    Spec {
        rtl: false,
        id: Uuid::from_u128(7),
        title: "r/OpenMultiplayerAI post ideas",
        subtitle: Some("Growth · 12 hours ago · Next: in 11h"),
        next: None,
        run: None,
        face: None,
        needs_you: None,
        position: None,
        count_menu: None,
        filter: None,
        arrows: vec![
            Arrow {
                part: Part::Previous,
                enabled: previous,
                name: "Previous result",
            },
            Arrow {
                part: Part::Next,
                enabled: true,
                name: "Next result",
            },
            Arrow {
                part: Part::Close,
                enabled: true,
                name: "Close",
            },
        ],
        hint: None,
        footer_width: None,
        tools: &TOOLS,
        documents: &[],
        open: "Open",
        actions,
        edit: None,
        metrics: None,
        focused: None,
        busy,
        page: None,
    }
}

const TOOLS: [Arrow<'static>; 2] = [
    Arrow {
        part: Part::Copy,
        enabled: true,
        name: "Copy reply",
    },
    Arrow {
        part: Part::Save,
        enabled: true,
        name: "Save reply as document",
    },
];

fn centre(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

#[test]
fn header_arrows_end_the_row_and_the_tools_end_the_footer_at_every_width() {
    let (mut view, _, _) = crate::managed_surface::tests::surface();
    let actions = vec![
        (Part::More, "Show more".to_owned(), false),
        (Part::Skip, "Skip".to_owned(), false),
    ];
    for width in [180.0, 420.0, 900.0] {
        let chrome = Chrome::new(&mut view.engine, &spec(&actions, false, true), width);
        let header = Rect::new(12.0, 50.0, width, chrome.header_height(width));
        let footer = Rect::new(12.0, 300.0, width, chrome.footer_height(width));
        assert!(header.h > 0.0 && header.h < 80.0, "{width}: {}", header.h);
        assert!(footer.h > 0.0 && footer.h < 140.0, "{width}: {}", footer.h);
        let parts = [
            Part::Previous,
            Part::Next,
            Part::Close,
            Part::Copy,
            Part::Save,
            Part::More,
            Part::Skip,
        ];
        for part in parts {
            let rect = chrome.rect_of(part, header, Some(footer)).unwrap();
            let inside = if matches!(part, Part::Copy | Part::Save | Part::More | Part::Skip) {
                footer
            } else {
                header
            };
            assert!(rect.w > 0.0 && rect.h > 0.0, "{part:?} at {width}");
            assert!(rect.x >= inside.x - 0.01 && rect.x + rect.w <= inside.x + inside.w + 0.01);
            assert!(rect.y >= inside.y - 0.01 && rect.y + rect.h <= inside.y + inside.h + 0.01);
            let (x, y) = centre(rect);
            assert_eq!(
                chrome.hit(header, Some(footer), x, y),
                Some(part),
                "{width}"
            );
        }
        let previous = chrome
            .rect_of(Part::Previous, header, Some(footer))
            .unwrap();
        let next = chrome.rect_of(Part::Next, header, Some(footer)).unwrap();
        let close = chrome.rect_of(Part::Close, header, Some(footer)).unwrap();
        assert!(previous.x < next.x && next.x < close.x, "‹ › × in order");
        let inset = Space::S3.px(Profile::Desktop);
        assert!(
            close.x + close.w >= header.x + header.w - inset - 0.01,
            "× ends the header"
        );
        let save = chrome.rect_of(Part::Save, header, Some(footer)).unwrap();
        assert!(
            save.x + save.w >= footer.x + footer.w - inset - 0.01,
            "the result's tools end the footer"
        );
        let copy = chrome.rect_of(Part::Copy, header, Some(footer)).unwrap();
        let more = chrome.rect_of(Part::More, header, Some(footer)).unwrap();
        let skip = chrome.rect_of(Part::Skip, header, Some(footer)).unwrap();
        assert!(
            more.x <= footer.x + inset + 0.01,
            "the decisions start the footer"
        );
        assert!(more.x < skip.x || skip.y > more.y);
        assert!(copy.x < save.x, "copy, then save");
        let targets = chrome.targets(header, Some(footer));
        assert_eq!(targets.len(), parts.len(), "every control is a target");
    }
}

/// **The header of the canvas's *Structured brief*** (Steven, 2026-11-29:
/// "a much cleaner header and footer"): the Bot's face, the Routine's name
/// over its line, *Needs you*, then ‹ *1 of 5* › — the position opening the
/// queue's menu — the size button and ×. The footer: *Done* leads, *Edit
/// routine* ends it after the tools.
#[test]
fn the_header_names_the_routine_and_the_footer_ends_with_edit_routine() {
    let (mut view, _, _) = crate::managed_surface::tests::surface();
    let actions = vec![
        (Part::Ok, "Done".to_owned(), true),
        (Part::RunAgain, "Run again".to_owned(), false),
        (Part::Skip, "Skip".to_owned(), false),
    ];
    let mut spec = spec(&actions, false, true);
    spec.face = Some((3, "Growth"));
    spec.needs_you = Some("Needs you");
    spec.position = Some("1 of 5");
    spec.count_menu = Some("Show results from");
    spec.edit = Some(("Edit routine", "Edit the routine"));
    spec.arrows.insert(
        2,
        Arrow {
            part: Part::Expand,
            enabled: true,
            name: "Full view",
        },
    );
    let width = 720.0;
    let chrome = Chrome::new(&mut view.engine, &spec, width);
    let header = Rect::new(0.0, 0.0, width, chrome.header_height(width));
    let footer = Rect::new(0.0, 300.0, width, chrome.footer_height(width));
    let at = |part| chrome.rect_of(part, header, Some(footer)).unwrap();
    let (previous, count, next) = (at(Part::Previous), at(Part::Count), at(Part::Next));
    assert!(
        previous.x + previous.w <= count.x && count.x + count.w <= next.x,
        "the position sits between the arrows"
    );
    assert!(next.x < at(Part::Expand).x && at(Part::Expand).x < at(Part::Close).x);
    let (x, y) = centre(count);
    assert_eq!(chrome.hit(header, Some(footer), x, y), Some(Part::Count));

    let (done, run, skip) = (at(Part::Ok), at(Part::RunAgain), at(Part::Skip));
    assert!(done.x < run.x && run.x < skip.x, "Done, Run again, Skip");
    let edit = at(Part::EditRoutine);
    let save = at(Part::Save);
    assert!(save.x < edit.x, "Edit routine after the tools");
    let inset = Space::S3.px(Profile::Desktop);
    assert!(edit.x + edit.w >= footer.x + footer.w - inset - 0.01);
    let (x, y) = centre(edit);
    assert_eq!(
        chrome.hit(header, Some(footer), x, y),
        Some(Part::EditRoutine)
    );
}

#[test]
fn disabled_arrows_and_busy_actions_do_not_act_but_close_does() {
    let (mut view, _, _) = crate::managed_surface::tests::surface();
    let actions = vec![(Part::Skip, "Skip".to_owned(), false)];
    let width = 420.0;
    let chrome = Chrome::new(&mut view.engine, &spec(&actions, true, false), width);
    let header = Rect::new(0.0, 0.0, width, chrome.header_height(width));
    let footer = Rect::new(0.0, 200.0, width, chrome.footer_height(width));
    for (part, acts) in [
        (Part::Previous, None),
        (Part::Next, None),
        (Part::Skip, None),
        (Part::Close, Some(Part::Close)),
    ] {
        let (x, y) = centre(chrome.rect_of(part, header, Some(footer)).unwrap());
        assert_eq!(chrome.hit(header, Some(footer), x, y), acts, "{part:?}");
    }
}

#[test]
fn a_card_without_actions_or_a_result_has_no_footer() {
    let (mut view, _, _) = crate::managed_surface::tests::surface();
    let bare = Spec {
        tools: &[],
        documents: &[],
        open: "Open",
        ..spec(&[], false, true)
    };
    let chrome = Chrome::new(&mut view.engine, &bare, 420.0);
    assert_eq!(chrome.footer_height(420.0), 0.0);
}

/// **A long answer keeps its words** (Steven, 2026-11-25: "Show me the
/// text"): when the reading line — the answer, copy, save, *Show more* —
/// is wider than the footer, it wraps onto another line instead of
/// squeezing the answer down to "…", and nothing leaves the footer.
#[test]
fn a_long_answer_wraps_the_line_rather_than_eliding() {
    let (mut view, _, _) = crate::managed_surface::tests::surface();
    let label = "Approve and publish the draft";
    let actions = vec![
        (Part::Ok, label.to_owned(), true),
        (Part::More, "Show more".to_owned(), false),
        (Part::Skip, "Skip".to_owned(), false),
    ];
    let width = 320.0;
    let chrome = Chrome::new(&mut view.engine, &spec(&actions, false, true), width);
    let header = Rect::new(0.0, 0.0, width, chrome.header_height(width));
    let footer = Rect::new(0.0, 200.0, width, chrome.footer_height(width));
    let needed = koru_ui::button::ActionButton::new(
        label,
        koru_ui::button::ActionStyle::Primary,
        Some(icons::KEY_RETURN),
    )
    .width(&mut view.engine);
    let ok = chrome.rect_of(Part::Ok, header, Some(footer)).unwrap();
    assert!(
        ok.w >= needed - 0.5,
        "the answer is as wide as its words: {} < {needed}",
        ok.w
    );
    for part in [Part::Ok, Part::Copy, Part::Save, Part::More, Part::Skip] {
        let rect = chrome.rect_of(part, header, Some(footer)).unwrap();
        assert!(
            rect.x >= footer.x - 0.01 && rect.x + rect.w <= footer.x + footer.w + 0.01,
            "{part:?} stays in the footer"
        );
    }
    let copy = chrome.rect_of(Part::Copy, header, Some(footer)).unwrap();
    assert!(
        copy.y > ok.y || copy.x > ok.x + ok.w,
        "the tools follow the decisions, on their line or the next"
    );
}

/// **A lone primary action keeps its word** (Steven, 2026-11-25: "Still
/// not showing the full string"): alone in the footer, beside no tools,
/// it is as wide as its label and its Enter glyph.
#[test]
fn a_lone_primary_action_keeps_its_word() {
    let (mut view, _, _) = crate::managed_surface::tests::surface();
    let actions = vec![(Part::Ok, "Close".to_owned(), true)];
    for width in [240.0, 360.0, 720.0] {
        let mut spec = spec(&actions, false, true);
        spec.tools = &[];
        let chrome = Chrome::new(&mut view.engine, &spec, width);
        let header = Rect::new(0.0, 0.0, width, chrome.header_height(width));
        let footer = Rect::new(0.0, 200.0, width, chrome.footer_height(width));
        let needed = koru_ui::button::ActionButton::new(
            "Close",
            koru_ui::button::ActionStyle::Primary,
            Some(icons::KEY_RETURN),
        )
        .width(&mut view.engine);
        let close = chrome.rect_of(Part::Ok, header, Some(footer)).unwrap();
        assert!(
            close.w >= needed - 0.5,
            "at {width}: Close is {} wide, needs {needed}",
            close.w
        );
    }
    // And painted whole in exactly that width: the room the button leaves
    // its label is the label's own width, give or take rounding.
    let needed = koru_ui::button::ActionButton::new(
        "Close",
        koru_ui::button::ActionStyle::Primary,
        Some(icons::KEY_RETURN),
    )
    .width(&mut view.engine);
    let glyph = view
        .engine
        .icon_layout(icons::KEY_RETURN, koru_ui::button::ActionButton::ICON_SIZE)
        .width()
        + koru_ui::button::ActionButton::GAP;
    let room = needed - koru_ui::button::ActionButton::PAD_X * 2.0 - glyph;
    assert_eq!(
        view.engine
            .elided("Close", koru_draw::theme::role::row(), room),
        "Close"
    );
}
