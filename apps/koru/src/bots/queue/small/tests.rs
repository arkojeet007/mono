// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_ui::small_chat::Host;
use koru_draw::theme::Ink;

impl SmallChatView {
    pub(crate) fn answer_page_fixture(
        &mut self,
        snapshot: Arc<Snapshot>,
        settle: impl FnOnce(CardId),
    ) {
        assert!(self.showing_card());
        self.queue.answer_attached_fixture(snapshot, settle);
        assert!(self.take_request().is_none());
        assert!(!self.showing_card());
    }
}

#[test]
fn a_borrowed_surface_returns_with_its_draft_and_old_controls_retire() {
    let _lock = crate::tests::lock_theme();
    let mut ws = WorkspaceDoc::create(koru_core::WorkspaceId::new(), "Lab").unwrap();
    let header = Header {
        host: Host::Page {
            output: Some("Overview".into()),
        },
        bot: "Research".into(),
        avatar: 1,
        room_avatar: None,
        status: "Waiting".into(),
        title: "Page".into(),
        ink: Ink::Secondary,
    };
    let mut chat = Box::new(ChatSurface::new());
    chat.show_reply_for_host_test("Which page?");
    let thread = chat.shown_chat_id().unwrap();
    let scope = Scope {
        owner: 2,
        profile: Uuid::new_v4(),
        workspace: koru_ai_core::WorkspaceId::new(),
    };
    let original = std::ptr::from_ref(chat.as_ref());
    let mut host = SmallChatView::new(header, chat, scope, Sessions::default());
    host.set_viewport(380., 580.);
    assert!(host.visibility(Some(scope), true));
    let draw = |h: &mut SmallChatView| h.paint(&mut Scene::new(), Affine::IDENTITY, Lang::En, true);
    draw(&mut host);
    let output = host
        .controls()
        .into_iter()
        .find(|(_, label, _, _)| label == "Overview")
        .unwrap()
        .0;
    assert!(host.key(
        &mut ws,
        &Input::Character("draft".into()),
        Some("draft"),
        ModifiersState::empty()
    ));
    let key = |h: &mut SmallChatView, ws: &mut WorkspaceDoc, k| {
        h.key(ws, &Input::Named(k), None, ModifiersState::empty())
    };
    assert!(key(&mut host, &mut ws, NamedKey::F6));
    assert!(host.active_chat().is_none());
    assert!(key(&mut host, &mut ws, NamedKey::Escape));
    assert!(host.active_chat().is_some());
    let id = CardId::Question(Uuid::new_v4());
    assert!(!host.attach(ChatId::new(), id));
    assert!(host.attach(thread, id));
    draw(&mut host);
    assert!(host.active_chat().is_none());
    assert!(!host.accessible_action(output, accesskit::Action::Click));
    assert!(key(&mut host, &mut ws, NamedKey::Escape));
    draw(&mut host);
    assert!(!host.accessible_action(output, accesskit::Action::Click));
    assert!(key(&mut host, &mut ws, NamedKey::Escape));
    assert!(matches!(
        host.take_request(),
        Some(Request::Header(Control::Close))
    ));
    let old = host.controls()[0].0;
    let other = Scope { owner: 3, ..scope };
    assert!(host.visibility(Some(other), true));
    draw(&mut host);
    assert!(host.controls().is_empty());
    assert!(!host.accessible_action(old, accesskit::Action::Click));
    assert!(host.maintenance_deadline().is_none());
    let chat = host.into_chat();
    assert_eq!(chat.composer_text_for_host_test(), "draft");
    assert_eq!(std::ptr::from_ref(chat.as_ref()), original);
}
