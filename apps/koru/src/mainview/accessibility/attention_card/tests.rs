// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_ui::BotWorkControl;

fn shell() -> Shell {
    Shell {
        window: WindowSlot::from_raw(11),
        view: ViewSlot::from_raw(3),
        viewport: (960.0, 640.0),
        lang: Lang::En,
    }
}

fn card(token: u128) -> BotWorkSemantics {
    let back = ElKey::model(token, "attention-back");
    let answer = ElKey::model(token, "attention-approve");
    BotWorkSemantics {
        bounds: Rect::new(15.0, 40.0, 300.0, 400.0),
        name: "Needs you".into(),
        details: "Save the page?".into(),
        focus: answer,
        controls: vec![
            BotWorkControl {
                key: back,
                name: "Back to chat".into(),
                bounds: Rect::new(24.0, 45.0, 110.0, 32.0),
            },
            BotWorkControl {
                key: answer,
                name: "Approve".into(),
                bounds: Rect::new(24.0, 205.0, 100.0, 32.0),
            },
        ],
    }
}

#[test]
fn both_hosts_publish_the_card_and_route_only_its_painted_actions() {
    let cx = shell();
    for (host, offset) in [(MAIN, (130.0, 60.0)), (PANE, (0.0, 0.0))] {
        let mut shown = card(1);
        let root = card_node(&cx, host, shown.clone(), offset);
        assert_eq!(root.role, Role::Group);
        assert_eq!(root.label.as_deref(), Some("Needs you"));
        assert_eq!(
            root.bounds,
            Some(Rect::new(15.0 + offset.0, 40.0 + offset.1, 300.0, 400.0))
        );
        let details = &root.children[0];
        assert_eq!(details.role, Role::Label);
        assert_eq!(details.label.as_deref(), Some("Save the page?"));
        assert_eq!(
            request(&cx, &shown, details.occurrence, Action::Click),
            None
        );
        let button = &root.children[2];
        assert_eq!(button.role, Role::Button);
        assert_eq!(button.label.as_deref(), Some("Approve"));
        assert_eq!(
            button.bounds,
            Some(Rect::new(24.0 + offset.0, 205.0 + offset.1, 100.0, 32.0))
        );
        assert_eq!(focus(&cx, &shown), Some(button.occurrence));
        for (action, expected) in [
            (Action::Focus, Some(Request::Focus(shown.focus))),
            (Action::Click, Some(Request::Activate(shown.focus))),
            (Action::ScrollIntoView, None),
        ] {
            assert_eq!(button.actions.contains(&action), expected.is_some());
            assert_eq!(request(&cx, &shown, button.occurrence, action), expected);
        }
        shown.focus = ElKey::surface("composer", "input");
        assert_eq!(focus(&cx, &shown), None);
    }
}

#[test]
fn old_attention_buttons_retire_on_selection_change_and_close() {
    let cx = shell();
    let mut surfaces = Surfaces::default();
    let first = card_node(&cx, MAIN, card(1), (0.0, 0.0));
    surfaces.published([&first]);
    let next = card(2);
    let second = card_node(&cx, MAIN, next.clone(), (0.0, 0.0));
    surfaces.published([&second]);
    let retired = surfaces.take_retired();
    assert_eq!(retired.len(), 2);
    for old in &first.children[1..] {
        assert!(retired.contains(&old.occurrence));
        for action in [Action::Focus, Action::Click] {
            assert_eq!(request(&cx, &next, old.occurrence, action), None);
        }
    }
    let other = Shell {
        window: WindowSlot::from_raw(12),
        ..cx
    };
    let foreign = focus(&other, &next).unwrap();
    assert_eq!(request(&cx, &next, foreign, Action::Click), None);
    surfaces.published([]);
    let closed = surfaces.take_retired();
    assert!(closed.contains(&second.occurrence));
    assert!(
        second
            .children
            .iter()
            .all(|node| closed.contains(&node.occurrence))
    );
}
