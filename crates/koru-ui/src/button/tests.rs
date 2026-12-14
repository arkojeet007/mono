// SPDX-License-Identifier: MPL-2.0

//! Geometry only. What a button *looks* like needs eyes; where it *is* does not.

use super::*;

#[test]
fn compact_action_elision_respects_allocation_without_changing_its_name() {
    let mut engine = TextEngine::new();
    let name = "A very long document selection label that must remain accessible";
    for glyph in [None, Some(koru_draw::icons::ENTER)] {
        let button = ActionButton::new(name, ActionStyle::Secondary, glyph);
        for width in [0.0, 8.0, 30.0, 100.0, 500.0] {
            let (label, icon) = button.elided_content(&mut engine, width);
            let content = engine.simple_layout(&label, theme::role::row()).width()
                + icon.map_or(0.0, |glyph| {
                    engine.icon_layout(glyph, ActionButton::ICON_SIZE).width() + ActionButton::GAP
                });
            assert!(content <= (width - ActionButton::PAD_X * 2.0).max(0.0));
            assert_eq!(button.label, name);
        }
    }
}

#[test]
fn a_row_is_laid_out_from_the_right() {
    let rects = row_from_right(400.0, 100.0, &[90.0, 120.0]);
    assert_eq!(rects.len(), 2);
    // The last one owns the corner, whatever the others turned out to be.
    assert_eq!(rects[1].x + rects[1].w, 400.0);
    assert_eq!(rects[1].w, 120.0);
    // And the first sits a gap to its left.
    assert_eq!(rects[0].x + rects[0].w + GAP, rects[1].x);
    assert_eq!(rects[0].w, 90.0);
    for r in &rects {
        assert_eq!(r.y, 100.0);
        assert_eq!(r.h, H);
    }
}

/// Widening one button moves the *others* left and leaves the corner where it
/// was. That is the whole point of laying out from the right: a long label in
/// another language must not push the primary answer off the panel.
#[test]
fn a_longer_label_grows_leftwards() {
    let narrow = row_from_right(400.0, 0.0, &[90.0, 100.0]);
    let wide = row_from_right(400.0, 0.0, &[90.0, 200.0]);
    assert_eq!(
        narrow[1].x + narrow[1].w,
        wide[1].x + wide[1].w,
        "the corner is fixed"
    );
    assert!(wide[0].x < narrow[0].x, "everything else moved left");
}

#[test]
fn one_button_still_owns_the_corner() {
    let rects = row_from_right(300.0, 0.0, &[88.0]);
    assert_eq!(rects.len(), 1);
    assert_eq!(rects[0].x + rects[0].w, 300.0);
}

#[test]
fn no_buttons_is_no_rects_rather_than_a_panic() {
    assert!(row_from_right(300.0, 0.0, &[]).is_empty());
}

/// Secondary is the default because a confirmation dialog's safe answer is the
/// one that should be reachable without thinking about it.
#[test]
fn the_default_role_is_the_safe_one() {
    assert_eq!(ButtonRole::default(), ButtonRole::Secondary);
}

#[test]
fn compact_actions_measure_label_padding_and_optional_icon() {
    let mut engine = TextEngine::new();
    let plain = ActionButton::new("Replace", ActionStyle::Ghost, None).width(&mut engine);
    let icon = ActionButton::new(
        "Replace",
        ActionStyle::Primary,
        Some(koru_draw::icons::ENTER),
    )
    .width(&mut engine);
    assert!(icon > plain + ActionButton::GAP);
    assert_eq!(ActionButton::PAD_X, 6.0);
    assert_eq!(ActionButton::PAD_Y, 4.0);
    assert_eq!(
        ActionButton::H,
        theme::text_metrics::SM.line_height + ActionButton::PAD_Y * 2.0
    );
    assert!((ActionButton::ICON_SIZE - 14.0 * 0.90).abs() < 0.001);
}

#[test]
fn primary_action_hover_is_a_real_darken() {
    let colour = vello::peniko::Color::new([0.8, 0.6, 0.4, 1.0]);
    let hover = darkened(colour, 0.90);
    assert!(hover.components[0] < colour.components[0]);
    assert!(hover.components[1] < colour.components[1]);
    assert!(hover.components[2] < colour.components[2]);
    assert_eq!(hover.components[3], colour.components[3]);
}

/// **A lead is measured and recorded, and changes nothing without one**
/// (Bots P1.8 §20): its mark and gap widen the action; a plain draw records
/// what it always did; a led draw records the mark and its inks, and an
/// inert led draw the inert ink for both, whatever the lead asked.
#[test]
fn a_lead_widens_the_action_and_is_recorded_in_its_inks() {
    use koru_draw::inspect;
    let mut engine = TextEngine::new();
    let button = ActionButton::new("Full access", ActionStyle::Secondary, None);
    let lead = Lead {
        glyph: koru_draw::icons::WARNING,
        ink: theme::Ink::Notice,
        label: Some(theme::Ink::Notice),
    };
    let mark = engine
        .icon_layout(lead.glyph, ActionButton::ICON_SIZE)
        .width();
    assert_eq!(
        button.width_led(&mut engine, None),
        button.width(&mut engine)
    );
    let led = button.width_led(&mut engine, Some(lead));
    assert!((led - button.width(&mut engine) - mark - ActionButton::GAP).abs() < 0.001);

    let rect = Rect::new(10.0, 10.0, 160.0, ActionButton::H);
    let drawn = |draw: &dyn Fn(&mut Scene, &mut TextEngine)| {
        let capture = inspect::Frame::begin(
            1,
            Affine::IDENTITY,
            vello::kurbo::Rect::new(0.0, 0.0, 400.0, 100.0),
        );
        let mut engine = TextEngine::new();
        draw(&mut Scene::new(), &mut engine);
        let snapshot = capture.finish();
        let record = snapshot
            .records
            .iter()
            .find(|record| record.name == "KoruButton")
            .expect("the button's record")
            .clone();
        record
            .properties
            .iter()
            .map(|property| (property.name, property.value.clone()))
            .collect::<Vec<_>>()
    };
    let named = |props: &[(&str, String)], name: &str| {
        props
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.split(" -> ").next().unwrap_or_default().to_owned())
    };
    let plain = drawn(&|scene, engine| {
        button.draw_focused(scene, Affine::IDENTITY, engine, rect, false, false)
    });
    assert!(
        named(&plain, "lead ink").is_none(),
        "a plain draw records no lead"
    );
    let with = drawn(&|scene, engine| {
        button.draw_led(
            scene,
            Affine::IDENTITY,
            engine,
            rect,
            false,
            false,
            Some(lead),
        )
    });
    assert_eq!(named(&with, "lead ink").as_deref(), Some("Ink::Notice"));
    assert_eq!(named(&with, "label ink").as_deref(), Some("Ink::Notice"));
    assert_eq!(
        named(&with, "lead icon"),
        Some(format!("U+{:04X}", koru_draw::icons::WARNING as u32))
    );
    let inert = drawn(&|scene, engine| {
        button.draw_disabled_led(scene, Affine::IDENTITY, engine, rect, Some(lead))
    });
    assert_eq!(named(&inert, "lead ink").as_deref(), Some("Ink::Secondary"));
    assert_eq!(
        named(&inert, "label ink").as_deref(),
        Some("Ink::Secondary")
    );
}

#[test]
fn inverted_button_uses_foreground_ink_and_reports_its_token() {
    let mut engine = TextEngine::new();
    let mut canvas = Scene::new();
    let root = Affine::IDENTITY;
    let rect = Rect::new(0.0, 0.0, 200.0, 42.0);
    let capture = koru_draw::inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 200.0, 42.0));
    draw_button_enabled(
        &mut canvas,
        root,
        &mut engine,
        rect,
        "Start using Koru",
        ButtonRole::Inverted,
        true,
        false,
        true,
    );
    let records = capture.finish().records;
    let button = records
        .iter()
        .find(|r| r.name == "KoruButton")
        .expect("KoruButton record");
    assert!(
        button
            .properties
            .iter()
            .any(|p| p.name == "background token" && p.value == "theme::p().text")
    );
}

#[test]
fn sibling_buttons_share_baseline_regardless_of_descenders() {
    let mut engine = TextEngine::new();
    let mut canvas = Scene::new();
    let root = Affine::IDENTITY;
    let cancel_rect = Rect::new(0.0, 20.0, 90.0, H);
    let create_rect = Rect::new(100.0, 20.0, 140.0, H);

    let capture = koru_draw::inspect::Frame::begin(1, root, scene::rect(0.0, 0.0, 300.0, 80.0));
    draw_button_enabled(
        &mut canvas,
        root,
        &mut engine,
        cancel_rect,
        "Cancel",
        ButtonRole::Secondary,
        false,
        false,
        true,
    );
    draw_button_enabled(
        &mut canvas,
        root,
        &mut engine,
        create_rect,
        "Create project",
        ButtonRole::Primary,
        false,
        false,
        true,
    );
    let records = capture.finish().records;
    let label_ys: Vec<f64> = records
        .iter()
        .filter(|r| r.name == "Button label")
        .map(|r| r.bounds[1])
        .collect();
    assert_eq!(label_ys.len(), 2);
    assert!(
        (label_ys[0] - label_ys[1]).abs() < 0.01,
        "expected equal baseline y for 'Cancel' and 'Create project', got {label_ys:?}"
    );
}

/// **An icon-only action is centred** (2026-11-25: "Make sure the icons are
/// centered"): no label means no gap before the glyph, so its width is the
/// glyph and the air alone — the glyph sits in the middle of its square.
#[test]
fn an_icon_only_action_has_no_label_gap() {
    let mut engine = TextEngine::new();
    let glyph = koru_draw::icons::COPY;
    let icon_w = engine.icon_layout(glyph, ActionButton::ICON_SIZE).width();
    let width = ActionButton::icon(glyph, ActionStyle::Secondary).width(&mut engine);
    assert!(
        (width - (icon_w + ActionButton::PAD_X * 2.0)).abs() < 0.01,
        "{width} vs {icon_w}"
    );
    let labelled = ActionButton::new("OK", ActionStyle::Primary, Some(glyph)).width(&mut engine);
    let text_w = engine
        .simple_layout("OK", koru_draw::theme::role::row())
        .width();
    assert!(
        (labelled - (text_w + ActionButton::GAP + icon_w + ActionButton::PAD_X * 2.0)).abs() < 0.01,
        "a label keeps its gap"
    );
}
