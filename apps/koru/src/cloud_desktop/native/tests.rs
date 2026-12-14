// SPDX-License-Identifier: MPL-2.0
use super::*;
#[test]
fn only_one_local_ticket_format() {
    let token = "a".repeat(64);
    let t = format!("rfb1 35487 {token} A1bc_de-");
    assert_eq!(ticket(&t).unwrap().avatar, None);
    assert_eq!(
        ticket(&format!("{t} 47726f6b")).unwrap().title(),
        "Grok’s computer"
    );
    assert!(ticket(&format!("{t} 41ff")).is_none());
    assert!(ticket(&format!("{t} 410a")).is_none());
    let named = format!("{t} 47726f6b");
    assert_eq!(ticket(&named).unwrap().avatar, None);
    for face in [0, 17, 203] {
        let signed = ticket(&format!("{named} {face}")).unwrap();
        assert_eq!(signed.avatar, Some(face));
        assert_eq!(signed.title(), "Grok’s computer");
    }
    for bad in ["", "-1", "+7", "1 2", "03a", "256", "0000"] {
        assert!(ticket(&format!("{named} {bad}")).is_none());
    }
    for bad in [
        t.replace("35487", "80"),
        t.replace(&token, "a"),
        format!("{t} "),
        t.replace("A1bc_de-", "short"),
        t.replace("35487", "example.org:35487"),
    ] {
        assert!(ticket(&bad).is_none());
    }
}

#[test]
fn scale_to_fit_preserves_the_aspect_ratio_and_caption() {
    assert_eq!(
        fit(3440., 1440., 3440., 1440., true, true),
        Rect::new(0., 0., 3440., 1440.)
    );
    let r = fit(1280., 838., 1280., 800., true, false);
    assert_eq!(r, Rect::new(0., 38., 1280., 800.));
    for (w, h) in [(480., 360.), (1920., 1080.), (620., 1100.)] {
        let r = fit(w, h, 1280., 800., false, false);
        assert!((r.w / r.h - 1.6).abs() < 0.001);
        assert!(r.y >= theme::CAPTION_H && r.x >= 5.99);
        assert!(r.x + r.w <= w - 5.99 && r.y + r.h <= h - 5.99);
    }
}
