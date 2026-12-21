// SPDX-License-Identifier: MPL-2.0

//! The document pill, the reply's menu, and *Add to chat* (D88).

use super::*;
use std::time::{Duration, Instant};

use koru_ai_core::{
    AiProviderId, Chat, ChatId, ChatRole, MessageBlockId, MessageId, MessageState, ModelSelection,
    ReasoningChoice,
};
use koru_ai_wire::ChatTranscript;
use koru_ui::MenuItem;
use parley::layout::Affinity;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::reader::{Command, Reader};
use crate::{ChatSurface, ResponsePosition, ResponseSelection};

const REPLY: &str = "Koru keeps every workspace in one store, so workspaces stay together.";

fn transcript() -> ChatTranscript {
    let now = koru_ai_core::Timestamp::from_millis(1);
    let chat_id = ChatId::new();
    ChatTranscript {
        active_attempt: None,
        sources: Vec::new(),
        chat: Chat {
            id: chat_id,
            title: "Test chat".into(),
            private: false,
            current_model: ModelSelection {
                provider: AiProviderId::parse(AiProviderId::OPENAI).unwrap(),
                requested_model: "gpt-test".into(),
                default_reasoning: ReasoningChoice::Default,
            },
            branched_from: None,
            agent_working_folder: None,
            agent_mode: None,
            agent_fast: None,
            pinned_at: None,
            profile_id: None,
            bot: None,
            created_at: now,
            updated_at: now,
        },
        tool_policy: koru_ai_core::ChatToolPolicy {
            chat_id,
            mode: koru_ai_core::ToolMode::Manual,
            workspace_ids: Vec::new(),
        },
        tool_activities: Vec::new(),
        notices: Vec::new(),
        messages: Vec::new(),
        blocks: Vec::new(),
        pinned_documents: Vec::new(),
        feedback: Vec::new(),
        usage: Vec::new(),
        reasoning_control: None,
        agent_commands: None,
        attachments: Vec::new(),
    }
}

/// A chat on screen with one finished reply, laid out, nothing selected.
fn reply_surface() -> ChatSurface {
    let mut surface = ChatSurface::new();
    surface.lang = koru_i18n::Lang::En;
    surface.set_viewport(Rect::new(0.0, 0.0, 700.0, 520.0));
    let mut transcript = transcript();
    let message_id = MessageId::new();
    transcript.messages.push(koru_ai_core::Message {
        id: message_id,
        chat_id: transcript.chat.id,
        ordinal: 0,
        role: ChatRole::Assistant,
        state: MessageState::Complete,
        markdown: REPLY.into(),
        origin_message_id: None,
        provider: None,
        requested_model: None,
        resolved_model: None,
        error_class: None,
        created_at: koru_ai_core::Timestamp::from_millis(1),
        completed_at: Some(koru_ai_core::Timestamp::from_millis(2)),
    });
    transcript.blocks.push(koru_ai_core::MessageBlock {
        id: MessageBlockId::new(),
        message_id,
        ordinal: 0,
        kind: koru_ai_core::MessageBlockKind::Paragraph,
        markdown: REPLY.into(),
        plain_text: REPLY.into(),
    });
    surface.transcript = Some(transcript);
    surface.validated_ready = true;
    draw(&mut surface);
    surface
}

fn draw(surface: &mut ChatSurface) {
    surface.draw(&mut Scene::new(), Affine::IDENTITY);
}

/// Select `from..to` of the reply as a press in the reply would — the
/// keyboard leaves the composer — with the drag still held.
fn select(surface: &mut ChatSurface, from: usize, to: usize) {
    surface.focus = Focus::None;
    surface.composer.set_focused(false);
    surface.response_selection = Some(ResponseSelection {
        anchor: ResponsePosition {
            message: 0,
            block: Some(0),
            byte: from,
            affinity: Affinity::Downstream,
        },
        focus: ResponsePosition {
            message: 0,
            block: Some(0),
            byte: to,
            affinity: Affinity::Upstream,
        },
        dragging: true,
        pressed_link: None,
    });
}

/// Select and let go: the pill is up and drawn.
fn selected(surface: &mut ChatSurface, from: usize, to: usize) -> Rect {
    select(surface, from, to);
    assert!(surface.mouse_up());
    draw(surface);
    surface
        .add_pill
        .rect()
        .expect("letting go of a selection shows Add to chat")
}

fn ctrl_l(surface: &mut ChatSurface) -> bool {
    surface.key(&Key::Character("l".into()), Some("l"), koru_keys::PRIMARY)
}

/// **The pill shows when a selection is let go** — just over its first
/// line, inside the transcript, the arrow under the pointer — and goes on
/// Escape, on a scroll, on a press elsewhere, and with the selection.
#[test]
fn add_to_chat_appears_over_a_finished_selection_and_hides() {
    let mut surface = reply_surface();
    draw(&mut surface);
    assert!(
        surface.add_pill.rect().is_none(),
        "nothing selected, no pill"
    );

    // A press that selects nothing shows nothing.
    select(&mut surface, 4, 4);
    surface.mouse_up();
    draw(&mut surface);
    assert!(surface.add_pill.rect().is_none());

    let pill = selected(&mut surface, 5, 20);
    let area = surface.conversation_hit_rect;
    assert!(area.contains(pill.x, pill.y) && area.contains(pill.x + pill.w, pill.y + pill.h));
    let (layout, origin) = surface.response_layout(0, Some(0)).unwrap();
    let start = Cursor::from_byte_index(layout, 5, Affinity::Downstream).geometry(layout, 1.0);
    let line_top = origin.1 + start.y0 as f32;
    assert!(
        pill.y + pill.h <= line_top || pill.y >= origin.1 + start.y1 as f32,
        "the pill does not cover the selection's first line"
    );
    surface.mouse_move(pill.x + pill.w * 0.5, pill.y + pill.h * 0.5);
    assert_eq!(
        surface.cursor_icon(),
        CursorIcon::Default,
        "no hand (ADR-215)"
    );

    assert!(surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()));
    draw(&mut surface);
    assert!(surface.add_pill.rect().is_none(), "Escape hides it");
    assert!(surface.response_selection.is_some(), "the selection stays");

    selected(&mut surface, 5, 20);
    surface.scroll_by(MouseScrollDelta::LineDelta(0.0, -1.0));
    draw(&mut surface);
    assert!(surface.add_pill.rect().is_none(), "a scroll hides it");

    selected(&mut surface, 5, 20);
    surface.mouse_down(area.x + 2.0, area.y + area.h - 2.0);
    surface.mouse_up();
    draw(&mut surface);
    assert!(
        surface.add_pill.rect().is_none(),
        "a press elsewhere hides it"
    );

    selected(&mut surface, 5, 20);
    surface.response_selection = None;
    draw(&mut surface);
    assert!(surface.add_pill.rect().is_none(), "no selection, no pill");
}

/// **A press on the pill adds the selection**: a quote chip in the
/// composer, the caret under it, the keyboard there, the pill gone.
#[test]
fn clicking_add_to_chat_quotes_the_selection_into_the_composer() {
    let mut surface = reply_surface();
    let pill = selected(&mut surface, 0, 4);
    assert!(surface.mouse_down(pill.x + pill.w * 0.5, pill.y + pill.h * 0.5));
    surface.mouse_up();
    assert_eq!(surface.composer.text(), "> Koru");
    assert_eq!(surface.focus, Focus::Composer);
    assert!(surface.response_selection.is_none());
    draw(&mut surface);
    assert!(surface.add_pill.rect().is_none(), "used, it goes");
}

/// **Ctrl+L adds the selection** while the keyboard is in the transcript,
/// and moves the keyboard to the composer, where the comment is typed under
/// the chip.
#[test]
fn ctrl_l_adds_a_quote_chip_and_moves_focus_to_the_composer() {
    let mut surface = reply_surface();
    selected(&mut surface, 0, 4);
    assert!(ctrl_l(&mut surface));
    assert_eq!(surface.focus, Focus::Composer);
    assert!(surface.response_selection.is_none());
    for ch in "why?".chars() {
        let s = ch.to_string();
        surface.key(
            &Key::Character(s.as_str().into()),
            Some(&s),
            ModifiersState::empty(),
        );
    }
    assert_eq!(surface.composer.text(), "> Koru\n\nwhy?");
}

/// **The chord is the chat's while *Add to chat* is offered** (the user's
/// call, 2026-11-03) — wherever the keyboard is, the composer included,
/// whose policy refuses alignment in a message anyway. With nothing
/// selected, or the pill put away with Escape, the chat leaves it alone.
#[test]
fn ctrl_l_is_the_chats_while_the_pill_is_offered() {
    let entry = koru_keys::registry::get(koru_keys::ShortcutId::AddSelectionToChat);
    assert_eq!(entry.layer, koru_keys::Layer::Chat);
    assert_eq!(
        entry.shares_chord_with,
        Some(koru_keys::ShortcutId::AlignLeft)
    );
    assert_eq!(
        entry.chord,
        koru_keys::registry::get(koru_keys::ShortcutId::AlignLeft).chord
    );

    let mut surface = reply_surface();
    selected(&mut surface, 0, 4);
    surface.focus = Focus::Composer;
    surface.composer.set_focused(true);
    assert!(surface.add_to_chat_key_is_ours(), "in the composer too");
    assert!(ctrl_l(&mut surface));
    assert_eq!(surface.composer.text(), "> Koru");

    let mut surface = reply_surface();
    surface.focus = Focus::None;
    assert!(!surface.add_to_chat_key_is_ours(), "nothing selected");
    ctrl_l(&mut surface);
    assert!(surface.composer.is_blank());

    let mut surface = reply_surface();
    selected(&mut surface, 0, 4);
    surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty());
    assert!(!surface.add_to_chat_key_is_ours(), "put away");
    ctrl_l(&mut surface);
    assert!(surface.composer.is_blank());
}

/// **Ctrl+L after a real drag, as the window delivers it** (the user's
/// report, 2026-11-03): the press, the drag and the release on the reply,
/// then the Ctrl key's own press — which the shell hands the surface as a
/// key — then `L` with Windows' control character for text. The bare Ctrl
/// used to move the keyboard to the composer, and the `L` was refused.
#[test]
fn ctrl_l_after_a_mouse_selection_adds_it_as_the_window_delivers_it() {
    let mut surface = reply_surface();
    assert_eq!(surface.focus, Focus::Composer, "the keyboard starts there");
    let (layout, origin) = surface.response_layout(0, Some(0)).unwrap();
    let from = Cursor::from_byte_index(layout, 0, Affinity::Downstream).geometry(layout, 1.0);
    let to = Cursor::from_byte_index(layout, 4, Affinity::Downstream).geometry(layout, 1.0);
    let y = origin.1 + (from.y0 + from.y1) as f32 * 0.5;
    assert!(surface.mouse_down(origin.0 + from.x0 as f32 + 0.5, y));
    surface.mouse_move(origin.0 + to.x0 as f32, y);
    surface.mouse_up();
    draw(&mut surface);
    assert!(surface.add_pill.rect().is_some(), "the pill is up");

    let ctrl = koru_keys::PRIMARY;
    let modifier = if cfg!(target_os = "macos") {
        NamedKey::Super
    } else {
        NamedKey::Control
    };
    assert!(
        !surface.key(&Key::Named(modifier), None, ctrl),
        "a bare modifier is not a key the chat acts on"
    );
    assert_ne!(surface.focus, Focus::Composer, "and it moved nothing");
    assert!(surface.key(&Key::Character("l".into()), Some("\u{c}"), ctrl));
    assert_eq!(surface.composer.text(), "> Koru");
    assert_eq!(surface.focus, Focus::Composer);
}

/// **Two quotes, each with its comment, go out in order** as blockquotes
/// before the text under them.
#[test]
fn two_quotes_with_comments_send_as_blockquotes_in_order() {
    let mut surface = reply_surface();
    let (reader, commands, _updates) = Reader::test_pair();
    surface.reader = Some(reader);
    selected(&mut surface, 0, 4);
    assert!(ctrl_l(&mut surface));
    type_text(&mut surface, "something here");
    let start = REPLY.find("workspaces stay").unwrap();
    selected(&mut surface, start, REPLY.len() - 1);
    assert!(ctrl_l(&mut surface));
    type_text(&mut surface, "Another one");

    let expected = "> Koru\n\nsomething here\n\n> workspaces stay together\n\nAnother one";
    assert_eq!(surface.composer.text(), expected);
    assert!(surface.send_composer());
    let sent = std::iter::from_fn(|| commands.recv_timeout(Duration::from_millis(50)).ok())
        .find_map(|command| match command {
            Command::Send(request) => Some(request.markdown),
            _ => None,
        })
        .expect("the composer's send issues a turn");
    assert_eq!(sent, expected);
    assert!(surface.composer.is_blank());
}

fn type_text(surface: &mut ChatSurface, text: &str) {
    for ch in text.chars() {
        let s = ch.to_string();
        surface.key(
            &Key::Character(s.as_str().into()),
            Some(&s),
            ModifiersState::empty(),
        );
    }
}

/// **The reply's right-click menu offers Add to chat**, the same action.
#[test]
fn the_reply_menu_adds_the_selection_to_the_chat() {
    let mut surface = reply_surface();
    selected(&mut surface, 0, 4);
    let (layout, origin) = surface.response_layout(0, Some(0)).unwrap();
    let at = Cursor::from_byte_index(layout, 2, Affinity::Downstream).geometry(layout, 1.0);
    let (x, y) = (
        origin.0 + at.x0 as f32,
        origin.1 + (at.y0 + at.y1) as f32 * 0.5,
    );
    assert!(surface.context_menu(x, y));
    assert!(surface.response_menu.is_some());
    assert_eq!(
        ResponseMenuItem::AddToChat("Add to chat").label(),
        Cow::Borrowed("Add to chat")
    );
    draw(&mut surface);
    assert!(
        surface.add_pill.rect().is_none(),
        "the menu stands in for the pill"
    );
    assert!(surface.activate_response_menu_item(1));
    assert_eq!(surface.composer.text(), "> Koru");
    assert_eq!(surface.focus, Focus::Composer);
    assert!(surface.response_menu.is_none());
}

/// **The person's own card shows a quote behind the reply's bar**, right
/// over the comment on it; a message with no quote is untouched.
#[test]
fn a_sent_quote_reads_behind_the_bar_in_the_card() {
    assert_eq!(
        quote_bars("> first\n> line two\n\nwhy?\n\n> other\n\nAnother one"),
        "\u{2502} first\n\u{2502} line two\nwhy?\n\u{2502} other\nAnother one"
    );
    assert_eq!(quote_bars("> only a quote"), "\u{2502} only a quote");
    assert_eq!(quote_bars("a\n\nb > c"), "a\n\nb > c");
}

/// **One bar down a quoted passage** in the person's card (Steven,
/// 2026-11-25: "show the quote … continuous"): its `│` markers stay in the
/// text but take no room and no ink, its words are in the dim ink the card
/// fades, and the bar runs from the passage's first line to its last — over
/// a wrapped line and a blank line inside it — and stops at the comment.
#[test]
fn a_sent_quote_wears_one_bar_down_its_whole_passage() {
    let mut engine = koru_draw::text::TextEngine::new();
    let display = quote_bars(
        "> a quoted line long enough to wrap onto a second line in a narrow card\n>\n> after a blank\n\nmy comment",
    );
    let layout = crate::layout_cache::display_layout_with_faces(
        &mut engine,
        &display,
        &[],
        180.0,
        &std::collections::HashMap::new(),
    );
    let runs: Vec<(usize, f32, f32, vello::peniko::Color)> = layout
        .lines()
        .flat_map(|line| {
            line.items()
                .filter_map(|item| match item {
                    parley::PositionedLayoutItem::GlyphRun(run) => Some((
                        run.run().text_range().start,
                        run.offset(),
                        run.advance(),
                        run.style().brush.0,
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let marker = |at: usize| display[at..].starts_with('\u{2502}');
    for (start, _, advance, ink) in runs.iter().filter(|run| marker(run.0)) {
        assert!(*advance < 1.0, "the marker at {start} takes no room");
        assert_eq!(ink.components[3], 0.0, "and no ink");
    }
    let quoted_word = runs
        .iter()
        .find(|run| display[run.0..].starts_with("a quoted"))
        .unwrap();
    assert!(
        quoted_word.1 < 1.0,
        "quoted words start at the card's text edge"
    );
    assert_eq!(quoted_word.3, theme::p().text_dim);

    let spans = quote_bar_spans(&display, &layout);
    assert_eq!(spans.len(), 1, "one bar, not one per line: {spans:?}");
    let lines: Vec<_> = layout.lines().collect();
    assert!(lines.len() >= 5, "it wrapped");
    let comment_top = lines.last().unwrap().metrics().block_min_coord;
    assert_eq!(spans[0].0, 0.0, "from the first line");
    assert!(
        (spans[0].1 - comment_top).abs() < 0.5,
        "to the comment, not into it: {spans:?} {comment_top}"
    );
}

/// A chat with one long reply of `paragraphs` paragraphs, taller than the
/// transcript, scrolled to its top.
fn long_reply_surface(paragraphs: usize) -> ChatSurface {
    let mut surface = reply_surface();
    let transcript = surface.transcript.as_mut().unwrap();
    let message_id = transcript.messages[0].id;
    transcript.blocks.clear();
    for ordinal in 0..paragraphs {
        transcript.blocks.push(koru_ai_core::MessageBlock {
            id: MessageBlockId::new(),
            message_id,
            ordinal: ordinal as u32,
            kind: koru_ai_core::MessageBlockKind::Paragraph,
            markdown: REPLY.into(),
            plain_text: REPLY.into(),
        });
    }
    surface.messages_dirty = true;
    draw(&mut surface);
    surface.follow_tail = false;
    surface.conversation_scroll = 0.0;
    draw(&mut surface);
    surface
}

/// **A selection dragged past the transcript's foot scrolls it** (Steven,
/// 2026-11-25: "help me scroll down … with mouse select"): while the
/// pointer is held below the transcript it keeps scrolling, and the
/// selection reaches further down with it; letting go stops it.
#[test]
fn a_selection_dragged_past_the_foot_scrolls_the_transcript() {
    let mut surface = long_reply_surface(40);
    let area = surface.conversation_hit_rect;
    assert!(surface.conversation_extent > area.h * 2.0, "it overflows");
    select(&mut surface, 0, 2);

    // Well inside: no scroll.
    surface.mouse_move(area.x + 60.0, area.y + area.h * 0.5);
    assert!(surface.selection_scroll.is_none());

    // Below the foot: the selection reaches the last line in view, and a
    // tick later the transcript has moved and the selection with it.
    surface.mouse_move(area.x + 60.0, area.y + area.h + 40.0);
    let (speed, at) = surface.selection_scroll.expect("it scrolls");
    assert!(speed > 0.0, "down");
    let reached = surface.response_selection.as_ref().unwrap().focus.block;
    assert!(reached > Some(0), "to the text at the foot: {reached:?}");
    assert!(surface.maintain(at + std::time::Duration::from_millis(50)));
    assert!(surface.conversation_scroll > 0.0);
    let further = surface.response_selection.as_ref().unwrap().focus.block;
    assert!(further >= reached);
    assert!(
        surface.maintenance_deadline().is_some(),
        "and it asks for the next step"
    );

    // Let go: the transcript stays where it is and stops.
    surface.mouse_up();
    let scrolled = surface.conversation_scroll;
    surface.maintain(Instant::now() + std::time::Duration::from_millis(200));
    assert_eq!(surface.conversation_scroll, scrolled);
    assert!(surface.selection_scroll.is_none());

    // Above the top, it scrolls back up.
    select(&mut surface, 0, 2);
    surface.response_selection.as_mut().unwrap().focus.block = further;
    surface.mouse_move(area.x + 60.0, area.y - 30.0);
    let (speed, at) = surface.selection_scroll.expect("it scrolls");
    assert!(speed < 0.0, "up");
    surface.maintain(at + std::time::Duration::from_millis(50));
    assert!(surface.conversation_scroll < scrolled);
}

/// **`Shift`+`↓` past the transcript's foot brings it along**: the
/// selection's moving end stays in view.
#[test]
fn shift_down_past_the_foot_scrolls_the_selection_into_view() {
    let mut surface = long_reply_surface(40);
    let area = surface.conversation_hit_rect;
    select(&mut surface, 0, 2);
    surface.mouse_up();
    let shift_down = || Key::Named(NamedKey::ArrowDown);
    for _ in 0..60 {
        assert!(surface.key(&shift_down(), None, ModifiersState::SHIFT));
    }
    assert!(surface.conversation_scroll > 0.0, "it scrolled");
    let focus = surface.response_selection.as_ref().unwrap().focus;
    let (layout, origin) = surface.response_layout(focus.message, focus.block).unwrap();
    let caret = Cursor::from_byte_index(layout, focus.byte, focus.affinity).geometry(layout, 1.0);
    let bottom = origin.1 + caret.y1 as f32;
    assert!(
        bottom <= area.y + area.h + 0.5 && origin.1 + caret.y0 as f32 >= area.y - 0.5,
        "the selection's end is in view: {bottom} in {area:?}"
    );
}

#[test]
fn copying_selection_in_tool_cut_unfinalized_reply_uses_display_not_full_markdown() {
    let mut surface = ChatSurface::new();
    surface.lang = koru_i18n::Lang::En;
    surface.set_viewport(Rect::new(0.0, 0.0, 700.0, 520.0));
    let mut transcript = transcript();
    let message_id = MessageId::new();
    let commentary = "Earlier commentary from before the tool call ran in the background.\n\n";
    let answer = "Saved in: `docs/features/object-links/TECHNICAL.rev2.md` (ready).";
    let markdown = format!("{commentary}{answer}");
    let offset = commentary.len();
    transcript.messages.push(koru_ai_core::Message {
        id: message_id,
        chat_id: transcript.chat.id,
        ordinal: 0,
        role: ChatRole::Assistant,
        state: MessageState::Interrupted,
        markdown,
        origin_message_id: None,
        provider: None,
        requested_model: None,
        resolved_model: None,
        error_class: None,
        created_at: koru_ai_core::Timestamp::from_millis(1),
        completed_at: Some(koru_ai_core::Timestamp::from_millis(2)),
    });
    transcript.tool_activities.push(koru_ai_core::ToolActivity {
        id: koru_ai_core::ToolInvocationId::new(),
        attempt_id: koru_ai_core::InferenceAttemptId::new(),
        chat_id: transcript.chat.id,
        assistant_message_id: message_id,
        tool_name: "agent.read".into(),
        read_only: true,
        status: koru_ai_core::ToolActivityStatus::Complete,
        approval: koru_ai_core::ToolApproval::NotRequired,
        proposed_at: koru_ai_core::Timestamp::from_millis(1),
        started_at: Some(koru_ai_core::Timestamp::from_millis(1)),
        completed_at: Some(koru_ai_core::Timestamp::from_millis(2)),
        result_bytes: None,
        error_code: None,
        target_workspace_id: None,
        target_document_id: None,
        error_message: None,
        agent_label: Some("Read TECHNICAL.rev1.md".into()),
        agent_summary: None,
        agent_input: None,
        agent_output: None,
        text_offset: Some(offset as u32),
        display_target: None,
        live: None,
        parent: None,
    });
    // Interrupted/pending replies have no finalized blocks; layout renders `display`.
    assert!(transcript.blocks.is_empty());
    surface.transcript = Some(transcript);
    surface.validated_ready = true;
    draw(&mut surface);

    let target = "docs/features/object-links/TECHNICAL.rev2.md";
    let start = answer.find(target).unwrap();
    let end = start + target.len();
    surface.focus = Focus::None;
    surface.composer.set_focused(false);
    surface.response_selection = Some(ResponseSelection {
        anchor: ResponsePosition {
            message: 0,
            block: None,
            byte: start,
            affinity: Affinity::Downstream,
        },
        focus: ResponsePosition {
            message: 0,
            block: None,
            byte: end,
            affinity: Affinity::Upstream,
        },
        dragging: false,
        pressed_link: None,
    });
    assert_eq!(surface.selected_response_text().as_deref(), Some(target));

    crate::tests::COPIED.with(|copied| copied.borrow_mut().clear());
    assert!(surface.key(
        &Key::Character("c".into()),
        Some("\u{3}"),
        koru_keys::PRIMARY
    ));
    crate::tests::COPIED.with(|copied| assert_eq!(*copied.borrow(), [target]));
    assert_eq!(surface.copy_feedback.label(), Some("Copied"));
}

#[test]
fn copy_feedback_is_not_shown_when_clipboard_write_fails() {
    let mut surface = reply_surface();
    selected(&mut surface, 0, 4);
    crate::tests::COPIED.with(|copied| copied.borrow_mut().clear());
    crate::tests::CLIPBOARD_FAIL.with(|fail| fail.set(true));
    let handled = surface.key(
        &Key::Character("c".into()),
        Some("\u{3}"),
        koru_keys::PRIMARY,
    );
    crate::tests::CLIPBOARD_FAIL.with(|fail| fail.set(false));
    assert!(handled);
    crate::tests::COPIED.with(|copied| assert!(copied.borrow().is_empty()));
    assert_eq!(surface.copy_feedback.label(), None);
}
