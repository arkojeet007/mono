// SPDX-License-Identifier: MPL-2.0

//! Find in the chat (2026-11-26).

use super::*;
use koru_ai_core::{
    AiProviderId, Chat, ChatId, ChatRole, MessageBlockId, MessageId, MessageState, ModelSelection,
    ReasoningChoice,
};
use koru_ai_wire::ChatTranscript;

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

fn draw(surface: &mut ChatSurface) {
    surface.draw(&mut Scene::new(), Affine::IDENTITY);
}

/// A chat on screen with one reply of `paragraphs` paragraphs, at its top.
fn long_reply_surface(paragraphs: usize) -> ChatSurface {
    reply_surface(&vec![REPLY; paragraphs])
}

/// A chat on screen with one reply of these blocks, at its top.
fn reply_surface(blocks: &[&str]) -> ChatSurface {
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
    for (ordinal, block) in blocks.iter().enumerate() {
        transcript.blocks.push(koru_ai_core::MessageBlock {
            id: MessageBlockId::new(),
            message_id,
            ordinal: ordinal as u32,
            kind: koru_ai_core::MessageBlockKind::Paragraph,
            markdown: (*block).into(),
            plain_text: (*block).into(),
        });
    }
    surface.transcript = Some(transcript);
    surface.validated_ready = true;
    surface.messages_dirty = true;
    draw(&mut surface);
    surface.follow_tail = false;
    surface.conversation_scroll = 0.0;
    draw(&mut surface);
    surface
}

fn primary() -> ModifiersState {
    if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    }
}

fn type_text(surface: &mut ChatSurface, text: &str) {
    for ch in text.chars() {
        let s = ch.to_string();
        surface.key(
            &Key::Character(s.clone().into()),
            Some(&s),
            ModifiersState::empty(),
        );
    }
}

/// Case aside, as the words are written, and through a character whose
/// lower case is longer than itself.
#[test]
fn find_all_matches_case_aside_and_maps_back_to_the_words() {
    let hay = "Workspace, workspaces, WORKSPACE.";
    let found = find_all(hay, "workSPACE");
    assert_eq!(found.len(), 3);
    assert_eq!(&hay[found[0].clone()], "Workspace");
    assert_eq!(&hay[found[2].clone()], "WORKSPACE");
    assert!(find_all(hay, "").is_empty());
    // U+0130 lower-cases to two characters; the match still maps back.
    let turkish = "\u{130}stanbul and istanbul";
    let found = find_all(turkish, "stanbul");
    assert_eq!(found.len(), 2);
    assert_eq!(&turkish[found[0].clone()], "stanbul");
}

#[test]
fn find_buttons_use_a_pointer_even_over_transcript_text() {
    let mut surface = long_reply_surface(4);
    surface.key(&Key::Character("f".into()), Some("f"), primary());
    let bar = surface.find_layout().unwrap();
    for r in [bar.close, bar.previous, bar.next] {
        surface.mouse_move(r.x + r.w / 2., r.y + r.h / 2.);
        assert_eq!(surface.cursor_icon(), CursorIcon::Pointer);
    }
    surface.mouse_move(bar.query.x + 1., bar.query.y + 1.);
    assert_eq!(surface.cursor_icon(), CursorIcon::Text);
}

/// **Ctrl+F finds in the chat, as in a document** (Steven, 2026-11-26):
/// every match counted, Enter and Shift+Enter step and wrap, the current
/// match is brought into view, and Esc closes the bar.
#[test]
fn ctrl_f_finds_in_the_chat_steps_and_closes() {
    let mut surface = long_reply_surface(40);
    let f = Key::Character("f".into());
    assert!(surface.key(&f, Some("f"), primary()));
    assert!(surface.find.open && surface.find.focused);
    type_text(&mut surface, "WORKSPACE");
    assert_eq!(surface.find.matches.len(), 80, "two a paragraph");
    assert_eq!(surface.find.current, Some(0));
    draw(&mut surface);
    let top = surface.conversation_scroll;

    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty()));
    assert_eq!(surface.find.current, Some(1));
    for _ in 0..2 {
        surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::SHIFT);
    }
    assert_eq!(surface.find.current, Some(79), "wrapped to the last");
    assert!(
        surface.conversation_scroll > top,
        "the last match is brought into view"
    );
    assert_eq!(surface.find_count_words(), "80 of 80");

    // A query found nowhere says so.
    type_text(&mut surface, "zzz");
    assert!(surface.find.matches.is_empty());
    assert_eq!(surface.find_count_words(), "No results");

    assert!(surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()));
    assert!(!surface.find.open);
    assert!(surface.find.matches.is_empty());
}

#[test]
fn reopening_chat_find_selects_previous_query_for_stepping_or_overwriting() {
    let mut surface = reply_surface(&[REPLY]);
    let f = Key::Character("f".into());
    assert!(surface.key(&f, Some("f"), primary()));
    type_text(&mut surface, "workspace");
    assert_eq!(surface.find.matches.len(), 2);

    assert!(surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()));
    assert!(!surface.find.open);

    // Reopen: the previous query starts selected so Enter steps through it.
    assert!(surface.key(&f, Some("f"), primary()));
    assert!(surface.find.open && surface.find.focused);
    assert_eq!(surface.find.query.raw_text(), "workspace");
    assert!(surface.find.query.has_selection());
    assert_eq!(surface.find.current, Some(0));
    assert!(surface.key(&Key::Named(NamedKey::Enter), None, ModifiersState::empty()));
    assert_eq!(surface.find.current, Some(1));

    // Reopen again and start typing: the previous query is overwritten.
    assert!(surface.key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()));
    assert!(surface.key(&f, Some("f"), primary()));
    assert!(surface.find.query.has_selection());
    type_text(&mut surface, "store");
    assert_eq!(surface.find.query.raw_text(), "store");
    assert_eq!(surface.find.matches.len(), 1);
}

/// **Text in a reply's table is selected as text is** (Steven, 2026-11-27:
/// "I'm not able to select text inside a table"): a drag from one cell to
/// another selects what lies between, read cell by cell — a tab between
/// cells, a new line between rows — and copies so; a double click takes
/// the word in its cell; Shift+Right walks on through the table.
#[test]
fn text_in_a_reply_table_is_selected_and_copied() {
    let table = "| Field | Enter |\n| --- | --- |\n| Server Name | Koru |\n| Category | Productivity first |";
    let mut surface = reply_surface(&["Before the table.", table]);
    let message = 0;
    let block = surface.message_layouts[message]
        .blocks
        .iter()
        .position(|block| block.table.is_some())
        .expect("the table");
    let (grid, origin) = surface.response_table(message, Some(block)).unwrap();
    let text = grid.reading_text();
    assert_eq!(
        surface.message_layouts[message].blocks[block].text, text,
        "the block reads as its table"
    );
    let point = |row: usize, column: usize, byte: usize| {
        let layout = &grid.rows[row][column];
        let caret = Selection::from_byte_index(layout, byte, Affinity::Downstream)
            .focus()
            .geometry(layout, 1.0);
        (
            origin.0
                + grid.columns[..column].iter().sum::<f32>()
                + koru_markdown::table::CELL_PAD_X
                + caret.x0 as f32,
            origin.1
                + grid.row_heights[..row].iter().sum::<f32>()
                + koru_markdown::table::CELL_PAD_Y
                + ((caret.y0 + caret.y1) / 2.0) as f32,
        )
    };
    // From before "Name" to after "Ko".
    let from = point(1, 0, "Server ".len());
    let to = point(1, 1, "Ko".len());
    assert!(surface.mouse_down(from.0, from.1));
    surface.mouse_move(to.0, to.1);
    surface.mouse_up();
    assert_eq!(
        surface.selected_response_text().as_deref(),
        Some("Name\tKo")
    );
    assert!(surface.response_selection_contains(from.0 + 4.0, from.1));

    // Shift+Right takes one more character.
    assert!(surface.move_response_selection(&Key::Named(NamedKey::ArrowRight)));
    assert_eq!(
        surface.selected_response_text().as_deref(),
        Some("Name\tKor")
    );

    // A double click takes the word in its cell.
    let word = point_word(&surface, message, block, 2, 1);
    assert!(surface.mouse_double_click(word.0, word.1));
    assert_eq!(
        surface.selected_response_text().as_deref(),
        Some("Productivity")
    );
    // The I-beam over a cell's words.
    surface.pointer = word;
    assert_eq!(surface.cursor_icon(), CursorIcon::Text);
}

/// The middle of the first word of a table cell, on screen.
fn point_word(
    surface: &ChatSurface,
    message: usize,
    block: usize,
    row: usize,
    column: usize,
) -> (f32, f32) {
    let (grid, origin) = surface.response_table(message, Some(block)).unwrap();
    let layout = &grid.rows[row][column];
    let caret = Selection::from_byte_index(layout, 2, Affinity::Downstream)
        .focus()
        .geometry(layout, 1.0);
    (
        origin.0
            + grid.columns[..column].iter().sum::<f32>()
            + koru_markdown::table::CELL_PAD_X
            + caret.x0 as f32,
        origin.1
            + grid.row_heights[..row].iter().sum::<f32>()
            + koru_markdown::table::CELL_PAD_Y
            + ((caret.y0 + caret.y1) / 2.0) as f32,
    )
}
