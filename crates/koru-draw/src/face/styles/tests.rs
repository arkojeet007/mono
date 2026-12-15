// SPDX-License-Identifier: MPL-2.0
use super::*;

/// **Every style parses, every face of it draws, and a face is the same
/// picture every time** — the faces are numbered and stored, so a pick must
/// not drift.
#[test]
fn every_style_draws_every_face_the_same_way_each_time() {
    for (index, (label, _)) in STYLES.iter().enumerate() {
        let definition = definition(index).unwrap_or_else(|| panic!("{label} parses"));
        assert!(
            definition["meta"]["license"]["name"].as_str() == Some("CC0 1.0"),
            "{label} is CC0"
        );
        for face in 0..FACES_PER_STYLE {
            let first = choose(index, face, definition, false);
            let again = choose(index, face, definition, false);
            assert!(
                !first.components.is_empty()
                    || definition["components"]
                        .as_object()
                        .is_none_or(|c| c.is_empty()),
                "{label} {face}: something to draw"
            );
            fn names(c: &Chosen<'_>) -> Vec<String> {
                let mut names: Vec<String> = c.components.keys().map(|n| n.to_string()).collect();
                names.sort();
                names
            }
            assert_eq!(names(&first), names(&again), "{label} {face}");
            assert_eq!(first.colors, again.colors, "{label} {face}");
            let mut scene = Scene::new();
            draw(&mut scene, Affine::IDENTITY, 46.0, index, face, None);
            assert!(!scene.encoding().is_empty(), "{label} {face}: drew nothing");
        }
    }
}

/// **The faces of a style differ**: twelve picks of a style are not all the
/// same picture.
#[test]
fn a_styles_faces_are_not_all_alike() {
    for (index, (label, _)) in STYLES.iter().enumerate() {
        let definition = definition(index).unwrap();
        let mut seen = std::collections::HashSet::new();
        for face in 0..FACES_PER_STYLE {
            let chosen = choose(index, face, definition, false);
            let mut key: Vec<String> = chosen
                .components
                .iter()
                .map(|(name, (elements, _))| format!("{name}:{:p}", elements.as_ptr()))
                .collect();
            let mut colors: Vec<String> = chosen
                .colors
                .iter()
                .map(|(name, c)| format!("{name}:{c:?}"))
                .collect();
            key.sort();
            colors.sort();
            seen.insert((key, colors));
        }
        assert!(
            seen.len() >= 6,
            "{label}: only {} different faces",
            seen.len()
        );
    }
}

#[test]
fn transforms_and_colors_read_as_svg_says() {
    let moved = transform("translate(10 20) scale(2)");
    assert_eq!(
        moved * vello::kurbo::Point::new(1.0, 1.0),
        vello::kurbo::Point::new(12.0, 22.0)
    );
    let turned = transform("rotate(90 5 5)");
    let p = turned * vello::kurbo::Point::new(10.0, 5.0);
    assert!((p.x - 5.0).abs() < 1e-9 && (p.y - 10.0).abs() < 1e-9);
    assert_eq!(hex("#fff"), Some(Color::from_rgba8(255, 255, 255, 255)));
    assert_eq!(hex("#00000057"), Some(Color::from_rgba8(0, 0, 0, 0x57)));
    assert_eq!(hex("red"), None);
    assert_eq!(split(0), Some((0, 0)));
    assert_eq!(
        split(STYLED_FACES - 1),
        Some((STYLES.len() - 1, FACES_PER_STYLE - 1))
    );
    assert_eq!(split(STYLED_FACES), None);
}

/// **Seven styles move, and a moving face is the same face**: the animated
/// styles read motion from their own CSS, a moving face draws (with the
/// played variant's parts), and moving changes none of its picks.
#[test]
fn the_animated_styles_move_and_stay_the_same_face() {
    let moving: Vec<&str> = STYLES
        .iter()
        .enumerate()
        .filter(|(index, _)| animated(*index))
        .map(|(_, (label, _))| *label)
        .collect();
    assert_eq!(
        moving,
        [
            "Clay",
            "Critters",
            "Gaze",
            "Moods",
            "Thumbs",
            "Voxel Art",
            "Voxel Bot"
        ]
    );
    for (index, (label, _)) in STYLES.iter().enumerate() {
        let definition = definition(index).unwrap();
        for face in 0..FACES_PER_STYLE {
            let still = choose(index, face, definition, false);
            let moved = choose(index, face, definition, true);
            assert_eq!(still.colors, moved.colors, "{label} {face}");
            let mut scene = Scene::new();
            draw(&mut scene, Affine::IDENTITY, 46.0, index, face, Some(1234));
            assert!(!scene.encoding().is_empty(), "{label} {face}");
        }
    }
}

/// Cached still scenes and compiled moving display lists match uncached
/// drawing across every style and face, including backgrounds and transforms.
#[test]
fn cached_still_and_moving_faces_match_uncached_drawing() {
    let at = Affine::translate((12.5, 24.0)) * Affine::scale(1.5);
    for (index, (label, _)) in STYLES.iter().enumerate() {
        let def = definition(index).unwrap();
        let mot = motion(index);
        for face in 0..FACES_PER_STYLE {
            let expected_bg = background_from(def, &choose(index, face, def, false));
            assert_eq!(background(index, face), expected_bg, "{label} {face} bg");

            let mut cached_still = Scene::new();
            draw(&mut cached_still, at, 46.0, index, face, None);
            let mut uncached_still = Scene::new();
            draw_uncached(&mut uncached_still, at, 46.0, index, face, None);
            assert!(
                cached_still.encoding().draw_tags == uncached_still.encoding().draw_tags,
                "{label} {face} still draw_tags"
            );
            assert_eq!(
                cached_still.encoding().draw_data,
                uncached_still.encoding().draw_data,
                "{label} {face} still draw_data"
            );
            assert_eq!(
                cached_still.encoding().n_paths,
                uncached_still.encoding().n_paths,
                "{label} {face} still n_paths"
            );
            assert_eq!(
                cached_still.encoding().n_clips,
                uncached_still.encoding().n_clips,
                "{label} {face} still n_clips"
            );

            let mut cached_moving = Scene::new();
            draw(&mut cached_moving, at, 46.0, index, face, Some(1234));
            let mut uncached_moving = Scene::new();
            draw_uncached(
                &mut uncached_moving,
                at,
                46.0,
                index,
                face,
                (!mot.is_empty()).then_some((mot, 1234)),
            );
            assert!(
                cached_moving.encoding().draw_tags == uncached_moving.encoding().draw_tags,
                "{label} {face} moving draw_tags"
            );
            assert_eq!(
                cached_moving.encoding().draw_data,
                uncached_moving.encoding().draw_data,
                "{label} {face} moving draw_data"
            );
            assert_eq!(
                cached_moving.encoding().n_paths,
                uncached_moving.encoding().n_paths,
                "{label} {face} moving n_paths"
            );
            assert_eq!(
                cached_moving.encoding().n_clips,
                uncached_moving.encoding().n_clips,
                "{label} {face} moving n_clips"
            );
        }
    }
}
