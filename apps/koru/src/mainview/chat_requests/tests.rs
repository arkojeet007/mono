// SPDX-License-Identifier: MPL-2.0

use super::*;

/// An independent host can forward the request without constructing a
/// MainView, switching tabs, or handling the action on the chat surface.
struct Forwarder {
    chat: Box<ChatSurface>,
    requests: Vec<ChatRequest>,
}

impl ChatHost for Forwarder {
    fn handle_chat_request(&mut self, request: ChatRequest) -> bool {
        self.requests.push(request);
        true
    }

    fn active_chat(&mut self) -> Option<&mut ChatSurface> {
        Some(&mut self.chat)
    }

    fn active_bot(&mut self) -> Option<&mut BotView> {
        None
    }
}

#[test]
fn a_chat_without_the_main_window_hands_off_once() {
    let mut host = Forwarder {
        chat: Box::new(ChatSurface::new()),
        requests: Vec::new(),
    };
    host.chat.ask_for_agent_settings();
    assert!(!host.open_pending_bot_providers());
    assert!(!host.open_pending_ai_document());
    assert!(host.open_chat_settings());
    assert!(!host.open_chat_settings());
    assert!(matches!(
        host.requests.as_slice(),
        [ChatRequest::AgentSettings]
    ));
}

#[test]
fn settings_drains_both_sources_before_opening_the_tab() {
    let mut host = MainView::new();
    assert!(host.open_ai_chat_tab());
    let tab = host.tabs().active();
    host.ai_chat.ask_for_agent_settings();
    host.active_chat().unwrap().ask_for_agent_settings();
    assert!(host.open_chat_settings());
    assert!(!host.ai_chat.take_agent_settings_request());
    assert!(host.select(tab));
    assert!(!host.active_chat().unwrap().take_agent_settings_request());
}

#[test]
fn local_file_reference_opens_code_file_tab_and_stored_attachment_uses_preview() {
    let mut host = MainView::new();
    let local_path = std::path::PathBuf::from(if cfg!(windows) {
        r"C:\work\koru-mono\docs\TECHNICAL.rev1.md"
    } else {
        "/work/koru-mono/docs/TECHNICAL.rev1.md"
    });
    let local = koru_ai_ui::AttachmentOpenRequest {
        chat: koru_ai_ui::ChatId::new(),
        id: koru_ai_core::ChatAttachmentId::new(),
        name: "TECHNICAL.rev1.md".into(),
        reference_path: Some(local_path.clone()),
        preview: koru_ai_ui::AttachmentPreview::Text,
        owned: false,
    };
    assert!(host.handle_chat_request(ChatRequest::Attachment(local)));
    if koru_features::code() {
        assert!(host.file_preview.is_none());
        assert!(matches!(
            host.active_view(),
            TabView::CodeFile(view) if view.path() == local_path.as_path()
        ));
    } else {
        assert!(host.file_preview.is_some());
    }

    let stored = koru_ai_ui::AttachmentOpenRequest {
        chat: koru_ai_ui::ChatId::new(),
        id: koru_ai_core::ChatAttachmentId::new(),
        name: "uploaded.txt".into(),
        reference_path: None,
        preview: koru_ai_ui::AttachmentPreview::Text,
        owned: false,
    };
    assert!(host.handle_chat_request(ChatRequest::Attachment(stored)));
    assert!(host.file_preview.is_some());
}
