// SPDX-License-Identifier: MPL-2.0

//! The task's own window: where things stand, what a press on each does, and
//! what a screen reader is given.

use koru_core::attributes::{Lifecycle, Priority, TaskReason};
use koru_core::ids::ListId;
use koru_core::node::Node;
use koru_core::schema::Parent;
use koru_draw::theme::{Contrast, themes};
use koru_workspace_host::accessibility::Scope;

use super::*;

struct Fixture {
    workspace: Workspace,
    pane: TaskPane,
    task: NodeId,
}

fn fixture() -> Fixture {
    let mut ws = WorkspaceDoc::create(WorkspaceId::new(), "t").unwrap();
    let task = ws
        .insert(Parent::Root, Node::document("Buy oat milk").unwrap())
        .unwrap();
    ws.insert(Parent::Node(task), Node::paragraph("Two cartons").unwrap())
        .unwrap();
    koru_core::tasks::ensure_task(&mut ws, task, TaskReason::Explicit).expect("a task");
    let mut pane = TaskPane::open(&ws, task);
    pane.set_viewport(SIZE.0.0, SIZE.0.1);
    let mut f = Fixture {
        workspace: Workspace::new(ws),
        pane,
        task,
    };
    f.draw();
    f
}

impl Fixture {
    fn draw(&mut self) {
        let mut scene = Scene::new();
        self.pane.draw(
            &mut scene,
            &self.workspace,
            &ImageCache::default(),
            Affine::IDENTITY,
            false,
            (-1.0, -1.0),
        );
    }

    fn press(&mut self, at: (f32, f32)) -> bool {
        let ws = &mut self.workspace.ws;
        let handled = self.pane.mouse_down(ws, at.0, at.1, false);
        self.pane.mouse_up(ws);
        handled
    }

    fn put_in(&mut self, name: &str) {
        let id = ListId::new();
        self.workspace.ws.set_list(self.task, id).unwrap();
        self.pane.set_list_table_for_test(id, name);
        self.pane.adopt(&self.workspace.ws);
    }

    fn done(&self) -> bool {
        let node = self.workspace.ws.read(self.task).unwrap();
        koru_core::tasks::TaskFields::of(&node).lifecycle == Lifecycle::Completed
    }

    fn said(&self) -> Vec<SemanticNode> {
        let mut root = self.pane.semantics(ViewSlot::from_raw(1), Scope::Whole);
        assert_eq!(root.len(), 1, "everything hangs from one node");
        root.remove(0).children
    }

    fn chip(&self, is: fn(&ChipSpec) -> bool) -> Rect {
        self.pane
            .chips
            .iter()
            .find(|chip| is(&chip.spec))
            .expect("the chip is there")
            .at
    }
}

impl TaskPane {
    fn set_list_table_for_test(&mut self, id: ListId, name: &str) {
        let entry = koru_core::system::ListEntry {
            id,
            name: name.to_owned(),
            parent: None,
            color: None,
            order: None,
            created_ms: None,
            deleted_ms: None,
        };
        self.page.set_list_table(&[koru_core::system::ListNode {
            entry,
            parent: None,
            depth: 0,
            ordinal: 0,
            has_children: false,
        }]);
    }
}

#[test]
fn the_task_stands_between_the_header_and_where_it_is_kept() {
    let mut f = fixture();
    f.put_in("Week 49");
    f.draw();
    let pane = &f.pane;
    let (w, h) = pane.viewport;
    assert_eq!(pane.body.y, theme::CAPTION_H);
    assert!(pane.body.y + pane.body.h < h, "the bottom line has room");
    assert_eq!(pane.body.w, w);

    let check = pane.check_rect().expect("a checkbox");
    let chips: Vec<Rect> = pane.chips.iter().map(|chip| chip.at).collect();
    assert_eq!(chips.len(), 3, "list, due date, priority");
    assert!(chips[0].y >= check.y + check.h * 0.5, "under the title");
    for pair in chips.windows(2) {
        assert_eq!(pair[0].y, pair[1].y, "one line of them");
        assert!(pair[0].x + pair[0].w < pair[1].x);
    }
    let notes = &pane.page.doc().editor.body.rows[1];
    let top = pane.body.y + notes.y - pane.page.doc().editor.view.scroll;
    assert!(
        chips[0].y + chips[0].h <= top,
        "the notes start below the chips: {:?} against {top}",
        chips[0]
    );
    assert!(check.x >= 0.0 && check.x + check.w <= chips[0].x + 0.5);
}

#[test]
fn the_checkbox_completes_the_task_and_reopens_it() {
    let mut f = fixture();
    let at = f.pane.check_rect().unwrap().centre();
    assert!(f.press(at));
    assert!(f.done());
    f.draw();
    assert!(f.press(at));
    assert!(!f.done());
}

/// A press on a chip elsewhere goes to the list or the Tasks page. Here the
/// task is what the window is about, so the chips are how it is changed.
#[test]
fn a_chip_opens_its_picker_rather_than_leaving_the_window() {
    for which in [
        (|spec| matches!(spec, ChipSpec::Unset(koru_editor::chips::Unset::List)))
            as fn(&ChipSpec) -> bool,
        |spec| matches!(spec, ChipSpec::Due(_)),
        |spec| matches!(spec, ChipSpec::Unset(koru_editor::chips::Unset::Priority)),
    ] {
        let mut f = fixture();
        let at = f.chip(which);
        assert!(f.press((at.x + 6.0, at.y + at.h * 0.5)));
        let view = &f.pane.page.doc().editor.view;
        assert!(view.overlay.is_open());
        assert!(view.wants_task_view.is_none() && view.wants_task_list.is_none());
    }
}

#[test]
fn a_value_takes_the_place_of_its_offer() {
    let mut f = fixture();
    f.put_in("Week 49");
    f.workspace
        .ws
        .set_attribute(
            f.task,
            koru_core::attributes::KEY_PRIORITY,
            koru_core::AttrValue::Text(Priority::High.as_str().into()),
        )
        .expect("a priority");
    f.pane.adopt(&f.workspace.ws);
    f.draw();
    let labels: Vec<&str> = f.pane.chips.iter().map(|chip| &*chip.label).collect();
    assert_eq!(labels, ["Week 49", koru_editor::chips::DUE_NONE, "High"]);
    assert!(
        !f.pane
            .chips
            .iter()
            .any(|chip| matches!(chip.spec, ChipSpec::Unset(_)))
    );
}

#[test]
fn the_header_moves_docks_and_closes() {
    let mut f = fixture();
    assert!(f.pane.dock_rect().is_none(), "nothing to dock into yet");
    assert!(f.pane.set_dockable(true));
    f.draw();
    let dock = f.pane.dock_rect().expect("offered");
    let [minimize, ..] = caption::direct_controls(f.pane.header());
    assert!(dock.x + dock.w <= minimize.rect.x, "clear of the buttons");
    assert!(f.press(dock.centre()));
    assert!(f.pane.take_wants_dock());
    assert!(!f.pane.take_wants_dock(), "asked once");
    assert!(f.pane.take_window_request().is_none());
    let Some(Docked::Task { document, node }) = f.pane.take_docked() else {
        panic!("a task is handed over as one");
    };
    assert_eq!((document, node), (f.pane.document(), f.task));

    assert!(f.press((120.0, 12.0)));
    assert!(matches!(
        f.pane.take_window_request(),
        Some(WindowRequest::Drag)
    ));
    let close = caption::direct_controls(f.pane.header())[2].rect.centre();
    assert!(f.press(close));
    assert!(matches!(
        f.pane.take_window_request(),
        Some(WindowRequest::Close)
    ));
    assert!(!f.pane.page.request_close(), "closing asks nothing");
}

#[test]
fn a_press_in_the_notes_is_the_pages() {
    let mut f = fixture();
    let row = &f.pane.page.doc().editor.body.rows[1];
    let y = f.pane.body.y + row.y + row.height * 0.5;
    assert!(f.press((200.0, y)));
    let doc = f.pane.page.doc();
    assert_eq!(doc.editor.body.focus, 1, "the caret is in the notes");
    f.pane.key(
        &mut f.workspace.ws,
        &WinitKey::Character("!".into()),
        Some("!"),
        ModifiersState::empty(),
    );
    let notes = f.pane.notes();
    assert!(notes.contains('!'), "{notes}");
}

/// Every control has a name, a place and the press a pointer makes.
#[test]
fn a_screen_reader_gets_the_title_the_controls_and_the_notes() {
    let mut f = fixture();
    f.pane.set_dockable(true);
    f.put_in("Week 49");
    f.draw();
    let said = f.said();
    let labels: Vec<&str> = said
        .iter()
        .map(|node| node.label.as_deref().unwrap_or(""))
        .collect();
    assert!(labels.iter().all(|label| !label.is_empty()), "{labels:?}");
    assert_eq!(labels[0], "Buy oat milk");
    assert!(labels.contains(&"Two cartons"), "{labels:?}");
    assert!(labels.contains(&"List: Week 49"), "{labels:?}");
    for node in &said {
        let at = node.bounds.expect("a place");
        assert!(at.w > 0.0 && at.h > 0.0, "{:?}", node.label);
    }

    let check = said
        .iter()
        .find(|node| node.role == Role::CheckBox)
        .expect("a checkbox")
        .occurrence;
    let before = f.pane.semantics_revision();
    let ws = &mut f.workspace.ws;
    assert!(f.pane.accessibility_action(ws, check, Action::Click, None));
    assert!(f.done());
    assert_ne!(f.pane.semantics_revision(), before);

    let list = said
        .iter()
        .find(|node| node.label.as_deref() == Some("List: Week 49"))
        .unwrap()
        .occurrence;
    let ws = &mut f.workspace.ws;
    assert!(f.pane.accessibility_action(ws, list, Action::Click, None));
    assert!(f.pane.page.doc().editor.view.overlay.is_open());
}

#[test]
fn the_bottom_line_says_where_the_task_is_kept() {
    let mut f = fixture();
    let id = f.workspace.ws.id().unwrap();
    assert!(f.pane.set_pane_context(
        Vec::new(),
        koru_core::ProfileId::new(),
        vec![WorkspaceEntry::new(id, "Personal", 1)],
        Some(id),
    ));
    f.draw();
    assert_eq!(f.pane.kept_in(), "Saved to Personal");
    f.put_in("Week 49");
    f.draw();
    assert_eq!(f.pane.kept_in(), "Saved to Personal · Week 49");
}

#[test]
fn a_replaced_document_without_the_task_closes_the_window() {
    let mut f = fixture();
    let same = &f.workspace.ws;
    f.pane.reseat(same);
    assert!(f.pane.take_window_request().is_none());
    let other = WorkspaceDoc::create(WorkspaceId::new(), "other").unwrap();
    f.pane.reseat(&other);
    assert!(matches!(
        f.pane.take_window_request(),
        Some(WindowRequest::Close)
    ));
}

#[test]
fn the_frame_lays_out_in_every_theme_language_and_size() {
    for lang in koru_i18n::Lang::ALL {
        koru_i18n::with_current(lang, || {
            let mut f = fixture();
            f.pane.set_dockable(true);
            f.put_in("A list whose name is far too long for a window this small to show");
            for theme in [&themes::LIGHT_THEME, &themes::DARK_THEME] {
                for contrast in [Contrast::Standard, Contrast::High] {
                    for (w, h) in [SIZE.0, SIZE.1] {
                        let tree = f.pane.tree();
                        let frame = crate::input_engine::with(|engine| {
                            tree.layout(
                                engine,
                                &mut el::TextCache::default(),
                                Rect::new(0.0, 0.0, w, h),
                                el::FrameCx::new(theme, contrast),
                            )
                        });
                        assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);
                        for key in [TITLE, DOCK, KEPT_IN] {
                            if let Some(node) = frame.node(key) {
                                let at = node.rect;
                                assert!(at.w > 0.0 && at.x + at.w <= w, "{lang:?} {key:?} {at:?}");
                            }
                        }
                    }
                }
            }
        });
    }
}

/// After the first tree a client is sent differences, which leave the window's
/// own node out. A control that came later has to be under something in them:
/// AccessKit ends the process over a node without a parent, and did when the
/// notes of a task arrived after its window.
#[test]
fn what_comes_later_is_never_without_a_parent() {
    use koru_workspace_host::accessibility::{WindowSemantics, projection::build};
    use std::collections::{HashMap, HashSet};

    let mut ws = WorkspaceDoc::create(WorkspaceId::new(), "t").unwrap();
    let task = ws
        .insert(Parent::Root, Node::document("Buy oat milk").unwrap())
        .unwrap();
    let mut f = Fixture {
        pane: TaskPane::open(&ws, task),
        workspace: Workspace::new(ws),
        task,
    };
    let say = |f: &Fixture, scope| WindowSemantics {
        window: WindowSlot::from_raw(1),
        label: "t".into(),
        scale: 1.0,
        client: Rect::new(0.0, 0.0, SIZE.0.0, SIZE.0.1),
        focus: None,
        children: f.pane.semantics(ViewSlot::from_raw(1), scope),
        scope,
        retired: Vec::new(),
    };
    // Published before the window was ever laid out.
    let first = build(&say(&f, Scope::Whole), &HashMap::new());
    let held: HashSet<_> = first.update.nodes.iter().map(|(id, _)| *id).collect();
    let known = first.occurrences;

    let ws = &mut f.workspace.ws;
    koru_core::tasks::ensure_task(ws, task, TaskReason::Explicit).unwrap();
    ws.insert(Parent::Node(task), Node::paragraph("Two cartons").unwrap())
        .unwrap();
    f.pane.adopt(ws);
    f.pane.set_dockable(true);
    f.pane.set_viewport(SIZE.0.0, SIZE.0.1);
    f.draw();
    let later = build(&say(&f, Scope::Delta), &known);
    assert!(later.update.nodes.len() > held.len(), "more than at first");
    let named: HashSet<_> = later
        .update
        .nodes
        .iter()
        .flat_map(|(_, node)| node.children().to_vec())
        .collect();
    for (id, node) in &later.update.nodes {
        assert!(
            held.contains(id) || named.contains(id),
            "{:?} hangs from nothing",
            node.label()
        );
    }
}
