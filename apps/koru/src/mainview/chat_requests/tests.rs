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
