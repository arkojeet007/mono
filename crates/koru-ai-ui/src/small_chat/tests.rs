// SPDX-License-Identifier: MPL-2.0
use super::*;

fn header(host: Host) -> Header {
    Header {
        host,
        title: "ملخص · A long assignment title ".repeat(8),
        bot: "Research".into(),
        avatar: 0,
        room_avatar: None,
        status: "A long status ".repeat(12),
        ink: Ink::Secondary,
    }
}

#[test]
fn floating_name_hugs_the_picker_in_one_row_even_when_the_title_elides() {
    let mut engine = TextEngine::new();
    for lang in [Lang::En, Lang::Ar] {
        let mut h = header(Host::Desktop { can_float: true });
        h.title = "Claudio".into();
        h.status.clear();
        let mut chat = KoruSmallChat::new(h);
        chat.enable_thread_picker(true);
        chat.set_window_pin(false);
        for (width, split) in [(900., true), (380., false), (256., true)] {
            chat.set_list_header(split.then_some(HEIGHT));
            for long in [false, true] {
                if long {
                    chat.update(header(Host::Desktop { can_float: true }));
                }
                chat.layout(&mut engine, Rect::new(10., 15., width, 450.), lang);
                let frame = &chat.frame.as_ref().unwrap().1;
                assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
                assert_eq!(chat.header_rect().unwrap().h, HEIGHT.value);
                let face = frame.node(FACE).unwrap().rect;
                assert_eq!((face.w, face.h), (24., 24.));
                let (_, label, title) = chat.identity().unwrap();
                assert!(label.contains(chat.title()));
                assert!(title.h < 30.);
                let button = |control| chat.controls().iter().find(|b| b.control == control);
                assert_eq!(button(Control::Back).is_some(), !split);
                let picker = button(Control::Threads).unwrap().rect;
                let gap = if lang.is_rtl() {
                    title.x - picker.x - picker.w
                } else {
                    picker.x - title.x - title.w
                };
                assert!((-0.01..=4.01).contains(&gap));
                if !long {
                    assert!(title.w < 100.);
                }
                assert_eq!(face.centre().1, title.centre().1);
                assert_eq!(picker.centre().1, title.centre().1);
                assert!(button(Control::Close).is_some());
                let (x, y) = title.centre();
                assert_eq!(chat.hit(x, y).unwrap().control, Control::Threads);
                let mut short = chat.header.clone();
                short.title = "Claudio".into();
                short.status.clear();
                chat.update(short);
            }
        }
        chat.enter(true);
        chat.layout(&mut engine, Rect::new(0., 0., 900., 450.), lang);
        assert!(chat.controls().iter().any(|b| b.control == Control::Back));
    }
}

#[test]
fn one_measured_slot_and_visible_actions_on_both_hosts() {
    let mut engine = TextEngine::new();
    for host in [
        Host::Desktop { can_float: true },
        Host::Desktop { can_float: false },
        Host::Page {
            output: Some("Work ".repeat(50)),
        },
    ] {
        let mut view = KoruSmallChat::new(header(host.clone()));
        for lang in [Lang::Ar, Lang::En] {
            for width in [300., 460.] {
                for card in [false, true] {
                    view.enter(card);
                    let at = Rect::new(20., 40., width, 500.);
                    view.layout(&mut engine, at, lang);
                    let frame = &view.frame.as_ref().unwrap().1;
                    assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
                    let mut painted = vec![];
                    view.paint(
                        &mut Scene::new(),
                        Affine::IDENTITY,
                        &mut engine,
                        lang,
                        |_, _, r| painted.push(r),
                    );
                    assert_eq!(painted, vec![view.body().unwrap()]);
                    let body = painted[0];
                    assert!(view.identity().unwrap().1.contains(view.title()));
                    assert!(body.h > 300. && (body.w - width).abs() < 0.1);
                    let actions = view.controls();
                    let has = |a| actions.iter().any(|b| b.control == a);
                    assert!(has(Control::Back) && has(Control::Open) && has(Control::Close));
                    assert_eq!(
                        has(Control::Float),
                        matches!(host, Host::Desktop { can_float: true })
                    );
                    assert_eq!(has(Control::Output), view.on_page() && !card);
                    assert_eq!(actions[0].rect.x > actions[1].rect.x, lang.is_rtl());
                    for b in actions {
                        assert!(!b.name.is_empty());
                        assert!(b.rect.y + b.rect.h <= body.y);
                        assert_eq!(view.hit(b.rect.x + 1., b.rect.y + 1.).unwrap().key, b.key);
                    }
                }
            }
        }
    }
}

#[test]
fn keyboard_can_exit_the_header_and_actions_belong_to_an_opening() {
    let mut view = KoruSmallChat::new(header(Host::Desktop { can_float: true }));
    let mut engine = TextEngine::new();
    let at = Rect::new(0., 0., 380., 580.);
    view.layout(&mut engine, at, Lang::Ar);
    let old = view.controls()[0].key;
    for k in [NamedKey::F6, NamedKey::ArrowLeft, NamedKey::Enter] {
        assert!(view.key(&Input::Named(k), false, true));
    }
    assert_eq!(view.take_request(), Some(Control::Open));
    assert!(view.key(&Input::Named(NamedKey::Escape), false, true));
    assert_eq!(view.focused(), None);
    view.enter(true);
    view.layout(&mut engine, at, Lang::Ar);
    assert!(!view.activate(old, true));
    assert_eq!(view.take_request(), None);
    assert!(view.key(&Input::Named(NamedKey::F6), true, true));
    assert_eq!(view.focused(), Some(Control::Close));
}

#[test]
fn show_rail_sits_at_the_leading_edge_only_when_requested_and_mirrors_in_rtl() {
    let mut engine = TextEngine::new();
    for lang in [Lang::En, Lang::Ar] {
        let mut chat = KoruSmallChat::new(header(Host::Desktop { can_float: true }));
        chat.enable_thread_picker(true);
        chat.set_window_pin(false);
        chat.set_list_header(Some(HEIGHT));
        chat.set_show_rail(true);
        for card in [false, true] {
            chat.enter(card);
            let at = Rect::new(0., 0., 680., 450.);
            chat.layout(&mut engine, at, lang);
            let frame = &chat.frame.as_ref().unwrap().1;
            assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
            let show = chat
                .controls()
                .iter()
                .find(|b| b.control == Control::ShowRail)
                .expect("Show rail control");
            let close = chat
                .controls()
                .iter()
                .find(|b| b.control == Control::Close)
                .unwrap();
            assert_eq!(show.rect.x > close.rect.x, lang.is_rtl());
            assert_eq!(chat.controls().first().unwrap().control, Control::ShowRail);
            let (x, y) = show.rect.centre();
            assert_eq!(chat.hit(x, y).unwrap().control, Control::ShowRail);
            assert!(chat.key(&Input::Named(NamedKey::F6), false, lang.is_rtl()));
            assert_eq!(chat.focused(), Some(Control::ShowRail));
            assert!(chat.key(&Input::Named(NamedKey::Enter), false, lang.is_rtl()));
            assert_eq!(chat.take_request(), Some(Control::ShowRail));
        }
        chat.set_show_rail(false);
        chat.layout(&mut engine, Rect::new(0., 0., 680., 450.), lang);
        assert!(
            !chat
                .controls()
                .iter()
                .any(|b| b.control == Control::ShowRail)
        );
        assert_eq!(chat.focused(), None);
    }
}
