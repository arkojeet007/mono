// SPDX-License-Identifier: MPL-2.0
use super::*;

#[test]
fn workspace_tiles_fit_inside_the_same_ring_and_mirror_in_rtl() {
    for count in 1..=4 {
        let mut icon = Bubble {
            faces: (0..count).map(|i| (i as u8, i.to_string())).collect(),
            unread: true,
            ..Default::default()
        };
        let shape = icon.shape((64., 64.));
        let area = icon.face_bounds(shape.body);
        let tiles: Vec<_> = (0..count).map(|i| icon.face_tile(area, i)).collect();
        assert_eq!(tiles[0].h, if count == 4 { 20. } else { 41. });
        assert_eq!(tiles[0].w, if count == 1 { 41. } else { 20. });
        icon.rtl = true;
        for (i, r) in tiles.iter().enumerate() {
            assert!(r.x >= area.x && r.y >= area.y);
            assert!(r.x + r.w <= area.x + area.w && r.y + r.h <= area.y + area.h);
            assert!(
                tiles[..i]
                    .iter()
                    .all(|q| q.x + q.w < r.x || q.y + q.h < r.y || r.x + r.w < q.x)
            );
            let mirrored = icon.face_tile(area, i);
            assert_eq!(mirrored.x + r.x + r.w, area.x * 2. + area.w);
            assert_eq!(mirrored.y, r.y);
        }
        assert_eq!(icon.shape((64., 64.)).body, shape.body);
    }
}

#[test]
fn open_grows_ring_inward_and_hover_scales_ten_percent_inside_the_canvas() {
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let size = (SIZE * scale, SIZE * scale);
        let mut bubble = Bubble {
            count: Some("12".into()),
            faces: [(3, "Groky".into())].into(),
            ..Default::default()
        };
        let rest = bubble.shape(size);
        let face = bubble.face_bounds(rest.body);
        assert_eq!(face.centre(), rest.body.centre());
        assert_eq!(face.w, 41. * scale);

        // Opening the companion keeps the resting outline and thickens the ring inward.
        bubble.open = true;
        assert_eq!(bubble.shape(size), rest);
        let open_ring = bubble.ring_width(rest.body);
        assert_eq!(open_ring, 2.5 * scale);
        assert!(inset(rest.body, open_ring).x < face.x);

        // Hovering grows the bubble symmetrically by 10% while keeping body & badge
        // strictly inside the fixed `SIZE × SIZE` layered canvas.
        bubble.open = false;
        bubble.hover = true;
        let hovered = bubble.shape(size);
        assert!((hovered.body.w - rest.body.w * HOVER_SCALE).abs() < 1e-3);
        assert!((hovered.body.h - rest.body.h * HOVER_SCALE).abs() < 1e-3);
        assert!((hovered.body.centre().0 - rest.body.centre().0).abs() < 1e-3);
        assert!((hovered.body.centre().1 - rest.body.centre().1).abs() < 1e-3);
        assert!(hovered.body.x > 0. && hovered.body.y > 0.);
        assert!(hovered.body.x + hovered.body.w < size.0);
        assert!(hovered.body.y + hovered.body.h < size.1);
        let badge = hovered.badge.unwrap();
        assert!(badge.x >= 0. && badge.y >= 0.);
        assert!(badge.x + badge.w <= size.0 + 1e-3 && badge.y + badge.h <= size.1 + 1e-3);

        // Unread dot also stays inside the canvas when hovered.
        bubble.count = None;
        bubble.unread = true;
        let dot = bubble.shape(size).badge.unwrap();
        assert!(dot.x >= 0. && dot.y >= 0.);
        assert!(dot.x + dot.w <= size.0 && dot.y + dot.h <= size.1);

        // Hit shape uses binary hover hysteresis even mid-animation.
        bubble.hover_progress = Some(0.5);
        assert_eq!(bubble.hit_shape(size).body, hovered.body);
        bubble.hover = false;
        assert_eq!(bubble.hit_shape(size).body, rest.body);
    }
}

#[test]
fn working_pose_pulses_inside_the_ring_and_returns_to_rest() {
    let mut bubble = Bubble {
        unread: true,
        ..Default::default()
    };
    let shape = bubble.shape((SIZE, SIZE));
    let still = bubble.face_bounds(shape.body);
    bubble.pose = koru_draw::face::FacePose::at(800, 78);
    let moving = bubble.face_bounds(shape.body);
    assert!(moving.w < still.w);
    assert_eq!(moving.centre(), still.centre());
    assert_eq!(bubble.shape((SIZE, SIZE)), shape);
    bubble.pose = koru_draw::face::FacePose::at(1600, 78);
    assert_eq!(bubble.face_bounds(shape.body), still);
}

#[test]
fn unread_dot_straddles_the_avatar_corner_and_yields_to_a_count() {
    for scale in [1., 1.25, 1.5, 2.] {
        let side = SIZE * scale;
        for rtl in [false, true] {
            let mut bubble = Bubble {
                unread: true,
                rtl,
                ..Default::default()
            };
            let shape = bubble.shape((side, side));
            let dot = shape.badge.unwrap();
            let (x, y) = dot.centre();
            let body = Shape {
                badge: None,
                ..shape
            };
            assert!(body.contains(x, y + dot.h * 0.25));
            assert!(!body.contains(x, y - dot.h * 0.25));
            assert!(shape.contains(x, y - dot.h * 0.25));
            assert_eq!(x < side / 2., rtl);
            bubble.count = Some("12".into());
            assert_eq!(bubble.shape((side, side)).badge.unwrap().y, 0.);
        }
    }
}

#[test]
fn badge_overhang_is_inside_the_hit_shape_in_both_directions() {
    for scale in [1., 1.5, 2.] {
        for rtl in [true, false] {
            for n in ["1", "17", "4097", "4294967295", "١٧"] {
                let v = Bubble {
                    count: Some(n.into()),
                    rtl,
                    ..Default::default()
                };
                let size = SIZE * scale;
                let shape = v.shape((size, size));
                let r = shape.badge.unwrap();
                assert!(r.x >= 0. && r.x + r.w <= size && r.y >= 0.);
                let x = r.x + r.w * 0.5;
                assert!(shape.contains(x, 2. * scale));
                assert!(!shape.body.contains(x, 2. * scale));
                assert!(!shape.contains(0., 0.));
                assert!(shape.contains(size / 2., size / 2.));
                assert!(!shape.contains(size, size));
            }
        }
    }
}
