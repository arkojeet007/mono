// SPDX-License-Identifier: MPL-2.0

use std::time::{Duration, Instant, UNIX_EPOCH};

use koru_ai_core::{AiProviderId, Chat, ModelSelection, ReasoningChoice, Timestamp};
use koru_ai_wire::ChatTranscript;

use super::*;
use crate::reader::{Command, Reader, Update};
use crate::{message_content_width, usage::message_content_height};

fn agent_transcript(provider: &str) -> ChatTranscript {
    let chat_id = ChatId::new();
    let now = Timestamp::from_millis(1);
    ChatTranscript {
        active_attempt: None,
        chat: Chat {
            id: chat_id,
            title: "Agent chat".into(),
            private: false,
            current_model: ModelSelection {
                provider: AiProviderId::parse(provider).unwrap(),
                requested_model: koru_ai_core::AGENT_DEFAULT_MODEL.into(),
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
        sources: Vec::new(),
        reasoning_control: None,
        agent_commands: None,
        attachments: Vec::new(),
    }
}

fn png(width: u32, height: u32) -> koru_clipboard::PngBitmap {
    let rgba = vec![200; (width * height * 4) as usize];
    koru_clipboard::PngBitmap {
        width,
        height,
        bytes: koru_clipboard::png(width, height, &rgba).unwrap(),
    }
}

#[test]
fn composer_chip_shortens_long_names_but_keeps_extensions_and_full_drafts() {
    let file = Draft::reference(
        PathBuf::from("CFTC Staff Letter 26 - Passive Software Provider.pdf"),
        AttachmentKind::File,
    );
    assert_eq!(file.chip_label(), "CFTC S…ovider.pdf");
    assert_eq!(file.tile().chip_label(), file.chip_label());
    assert_eq!(
        file.file_name,
        "CFTC Staff Letter 26 - Passive Software Provider.pdf"
    );

    let folder = Draft::reference(
        PathBuf::from("research.materials.archive"),
        AttachmentKind::Folder,
    );
    assert_eq!(folder.chip_label(), "resear…rchive");
    assert_eq!(folder.tile().chip_label(), folder.chip_label());

    let short = Draft::reference(PathBuf::from("notes.pdf"), AttachmentKind::File);
    assert_eq!(short.chip_label(), "notes.pdf");

    let unicode = Draft::reference(
        PathBuf::from("日本語の長いファイル名の詳細資料.pdf"),
        AttachmentKind::File,
    );
    assert_eq!(unicode.chip_label(), "日本語の長い…名の詳細資料.pdf");
}

#[test]
fn local_reference_tile_keeps_its_path_for_open_and_save() {
    let draft = Draft::reference(
        PathBuf::from("C:/Reports/Quarterly review.pdf"),
        AttachmentKind::File,
    );
    let pending = draft.tile();
    assert_eq!(pending.source, AttachmentSource::Path);
    assert_eq!(
        pending.reference_path.as_deref(),
        Some("C:/Reports/Quarterly review.pdf")
    );

    let sent = ChatAttachment {
        id: draft.id,
        message_id: None,
        ordinal: None,
        kind: draft.kind,
        source: draft.source,
        file_name: draft.file_name.clone(),
        media_type: "application/pdf".into(),
        byte_count: 0,
        dimensions: None,
        origin: None,
        reference_path: draft.reference_path.clone(),
        created_at: koru_ai_core::Timestamp::from_millis(1),
    };
    assert_eq!(Tile::of(&sent), pending);
    let request = AttachmentOpenRequest::from_tile(ChatId::new(), &pending, false);
    assert_eq!(
        request.reference_path.as_deref(),
        Some(std::path::Path::new("C:/Reports/Quarterly review.pdf"))
    );
    assert!(!request.owned);
}

#[test]
fn opening_a_pasted_text_tile_carries_owned_scope_for_bot_chats() {
    let chat = ChatId::new();
    let tile = Tile::of(&ChatAttachment {
        id: ChatAttachmentId::new(),
        message_id: None,
        ordinal: None,
        kind: AttachmentKind::File,
        source: AttachmentSource::Clipboard,
        file_name: "Pasted text.txt".into(),
        media_type: "text/plain".into(),
        byte_count: 42,
        dimensions: None,
        origin: None,
        reference_path: None,
        created_at: koru_ai_core::Timestamp::from_millis(1),
    });

    let mut ordinary = ChatSurface::new();
    assert!(ordinary.open_tile(chat, &tile));
    let req = ordinary
        .take_attachment_open_request()
        .expect("ordinary open request");
    assert_eq!(req.preview, AttachmentPreview::Text);
    assert!(!req.owned);

    let mut owned = ChatSurface::new_owned_at(None);
    assert!(owned.open_tile(chat, &tile));
    let req = owned
        .take_attachment_open_request()
        .expect("owned open request");
    assert_eq!(req.preview, AttachmentPreview::Text);
    assert!(req.owned);
}

fn surface_with_agent_chat() -> (ChatSurface, ChatId, std::sync::mpsc::Receiver<Command>) {
    let mut surface = ChatSurface::new();
    let (reader, commands, _updates) = Reader::test_pair();
    let transcript = agent_transcript("agent-claude");
    let chat = transcript.chat.id;
    surface.reader = Some(reader);
    surface.transcript = Some(transcript);
    (surface, chat, commands)
}

fn stored(chat: ChatId, draft: &Draft) -> Event {
    Event::Stored {
        chat,
        id: draft.id,
        result: Ok(ChatAttachment {
            id: draft.id,
            message_id: None,
            ordinal: None,
            kind: AttachmentKind::Image,
            source: AttachmentSource::Clipboard,
            file_name: draft.file_name.clone(),
            media_type: "image/png".into(),
            byte_count: draft.byte_count,
            dimensions: draft.size,
            origin: None,
            reference_path: None,
            created_at: Timestamp::from_millis(2),
        }),
    }
}

#[test]
fn a_pasted_screenshot_is_named_like_a_screenshot_file() {
    // 2023-11-14 22:13:20 UTC.
    let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    assert_eq!(screenshot_name(at), "screenshot-2023-11-14-221320.png");
    let draft = Draft::pasted(png(4, 2), at);
    assert_eq!(draft.size, Some((4, 2)));
    assert_eq!(draft.state, DraftState::Storing);
    assert!(
        koru_ai_core::attachments::allowed_type(&draft.file_name).is_some(),
        "the name passes the allowlist"
    );
}

#[test]
fn sent_attachment_pills_match_composer_height_and_wrap() {
    let mut wide = Tile {
        id: ChatAttachmentId::new(),
        kind: AttachmentKind::Image,
        source: AttachmentSource::Clipboard,
        reference_path: None,
        size: Some((400, 200)),
        name: "wide.png".into(),
        byte_count: 0,
        chip_width: 0.0,
    };
    let mut tall = Tile {
        size: Some((100, 400)),
        ..wide.clone()
    };
    let mut engine = TextEngine::new();
    wide.measure_chip(&mut engine, 1_000.0);
    tall.measure_chip(&mut engine, 1_000.0);
    let (rects, height) = card_tiles(&[wide.clone(), tall.clone()], 1_000.0);
    assert_eq!(rects[0].w, wide.chip_width);
    assert_eq!(rects[1].w, tall.chip_width);
    assert_eq!(rects[0].h, koru_ui::label_chip::Size::Regular.height());
    assert_eq!(rects[1].y, 0.0);
    assert_eq!(height, rects[0].h);
    let narrow = wide.chip_width + tall.chip_width + TILE_GAP - 1.0;
    let (rects, height) = card_tiles(&[wide, tall], narrow);
    assert_eq!(rects[1].x, 0.0);
    assert_eq!(rects[1].y, rects[0].h + TILE_GAP);
    assert_eq!(height, rects[0].h * 2.0 + TILE_GAP);
    assert_eq!(card_tiles(&[], 100.0).1, 0.0);
}

#[test]
fn a_refusal_reads_in_the_persons_language() {
    let failure = |code: &str| Failure {
        code: code.into(),
        message: String::new(),
        retryable: false,
        details: Default::default(),
    };
    assert_eq!(
        failure_line(&failure(attachment_codes::TOO_LARGE), Lang::En).0,
        "Larger than 20 MB."
    );
    assert_eq!(
        failure_line(&failure("ai_unavailable"), Lang::En).0,
        "Koru AI isn't available."
    );
    assert_eq!(
        failure_line(&failure("something_new"), Lang::De).0,
        koru_i18n::t(Lang::De, Key::AiAttachmentFailed)
    );
}

#[test]
fn a_paste_on_a_chat_that_is_not_an_agents_says_so_and_reads_nothing() {
    let mut surface = ChatSurface::new();
    surface.transcript = Some(agent_transcript(AiProviderId::OPENAI));
    assert!(surface.begin_attachment_paste());
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiAttachmentsAgentsOnly))
    );
    assert!(!surface.clipboard_reading);
}

const LONG: &str = "First the site.\nThen the mail.";

/// **A long text stands beside the message**, as a file the agent reads. Two
/// of them can be told apart.
#[test]
fn a_pasted_text_stands_beside_the_message() {
    let (mut surface, _chat, _commands) = surface_with_agent_chat();
    surface.composer.set_text("is this clear?");
    for _ in 0..2 {
        surface.bring(Brought::Text(LONG.into()));
        assert!(surface.begin_attachment_paste());
    }
    let names: Vec<_> = surface
        .strip()
        .iter()
        .map(|d| d.file_name.as_str())
        .collect();
    assert_eq!(names, ["Pasted text.txt", "Pasted text 2.txt"]);
    for draft in surface.strip() {
        assert_eq!(draft.kind, AttachmentKind::File);
        assert_eq!(draft.bytes.as_deref(), Some(LONG.as_bytes()));
    }
    assert_eq!(surface.composer.text(), "is this clear?");
}

/// The message box keeps the text where nobody can take it beside: in a chat
/// with a model that reads no files, and in a message that is full.
#[test]
fn a_text_stays_in_the_message_where_it_cannot_stand_beside_it() {
    let mut surface = ChatSurface::new();
    surface.transcript = Some(agent_transcript(AiProviderId::OPENAI));
    assert!(!surface.takes_text_aside());
    // From the Launcher, which cannot know who answers.
    surface.hand_words("is this clear?", true);
    surface.bring(Brought::Text(LONG.into()));
    assert!(surface.begin_attachment_paste());
    assert_eq!(surface.composer.text(), format!("is this clear?\n\n{LONG}"));
    assert!(surface.status.is_none());
    assert!(surface.asked.is_some(), "and it still goes by itself");

    let (mut surface, chat, _commands) = surface_with_agent_chat();
    assert!(surface.takes_text_aside());
    for _ in 0..koru_ai_core::attachments::MAX_ATTACHMENTS_PER_MESSAGE {
        surface.add_draft(chat, Draft::pasted_text("a\nb".into(), "a.txt".into()));
    }
    assert!(!surface.takes_text_aside());
}

#[test]
fn a_draft_widens_the_composer_and_holds_the_send_until_it_is_stored() {
    let (mut surface, chat, commands) = surface_with_agent_chat();
    let plain = surface.composer_rect().h;
    let draft = Draft::pasted(png(8, 4), std::time::SystemTime::now());
    surface.add_draft(chat, draft.clone());
    assert!(surface.has_strip());
    // An attachment leaves the one-line inline composer: its chip band and
    // a separate controls row both need room, with the editor between them.
    assert_eq!(
        surface.composer_rect().h,
        plain + surface.strip_band() + crate::COMPOSER_TOOLBAR_H
    );
    assert!(surface.composer_text_rect().y > surface.composer_hit_rect.y);

    // Enter while it is being stored: nothing goes, and the line says why.
    assert!(surface.send_composer());
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiAttachmentAddingOne))
    );
    assert!(!matches!(commands.try_recv(), Ok(Command::Send(_))));

    // Stored: a message of the picture alone is sent, naming it.
    surface.attachment_work.inject(stored(chat, &draft));
    assert!(surface.maintain_attachments());
    assert!(surface.send_composer());
    let request = loop {
        match commands.recv_timeout(Duration::from_millis(200)).unwrap() {
            Command::Send(request) => break request,
            _ => continue,
        }
    };
    assert_eq!(request.attachment_ids, vec![draft.id]);
    assert!(request.markdown.is_empty());
    assert!(!surface.has_strip(), "the strip empties into the sent card");
    assert_eq!(surface.pending_user_tiles, vec![draft.tile()]);
}

#[test]
fn a_failed_draft_is_red_blocks_the_send_and_comes_out_with_its_cross() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    let draft = Draft::pasted(png(4, 4), std::time::SystemTime::now());
    surface.add_draft(chat, draft.clone());
    surface.attachment_work.inject(Event::Stored {
        chat,
        id: draft.id,
        result: Err(Failure {
            code: attachment_codes::STORAGE.into(),
            message: String::new(),
            retryable: true,
            details: Default::default(),
        }),
    });
    surface.maintain_attachments();
    assert_eq!(
        surface.strip()[0].state,
        DraftState::Failed { retryable: true }
    );
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiAttachmentDiskFull))
    );
    assert!(surface.send_composer());
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiAttachmentsRemoveFailed))
    );

    surface.composer_rect();
    let composer = surface.composer_hit_rect;
    let tile = surface
        .chip_band
        .chip_rect(
            0,
            composer.x + crate::COMPOSER_PAD_X,
            composer.y + crate::COMPOSER_PAD_TOP,
        )
        .unwrap();
    let cross = image_remove_rect(tile);
    assert_eq!(
        surface.strip_mouse_down(cross.x + cross.w * 0.5, cross.y + cross.h * 0.5),
        Some(true)
    );
    assert!(!surface.has_strip());
}

#[test]
fn the_message_limits_hold_in_the_strip() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    for _ in 0..koru_ai_core::attachments::MAX_ATTACHMENTS_PER_MESSAGE {
        surface.add_draft(chat, Draft::pasted(png(2, 2), std::time::SystemTime::now()));
    }
    surface.add_draft(chat, Draft::pasted(png(2, 2), std::time::SystemTime::now()));
    assert_eq!(
        surface.strip().len(),
        koru_ai_core::attachments::MAX_ATTACHMENTS_PER_MESSAGE
    );
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiAttachmentLimit))
    );
}

fn sent_request(commands: &std::sync::mpsc::Receiver<Command>) -> koru_ai_wire::SendTurnRequest {
    loop {
        match commands.recv_timeout(Duration::from_millis(200)).unwrap() {
            Command::Send(request) => return request,
            _ => continue,
        }
    }
}

/// A stored draft and some words, ready to send.
fn ready_to_send(surface: &mut ChatSurface, chat: ChatId) -> Draft {
    let draft = Draft::pasted(png(4, 4), std::time::SystemTime::now());
    surface.add_draft(chat, draft.clone());
    surface.attachment_work.inject(stored(chat, &draft));
    surface.maintain_attachments();
    surface.composer.set_text("look at this");
    draft
}

#[test]
fn a_refused_send_gives_the_message_back_with_the_named_attachment_red() {
    let (mut surface, chat, commands) = surface_with_agent_chat();
    let draft = ready_to_send(&mut surface, chat);
    assert!(surface.send_composer());
    sent_request(&commands);
    assert!(!surface.has_strip());
    assert!(surface.composer.is_blank());
    let mut failure = Failure {
        code: attachment_codes::MISSING.into(),
        message: "This file is no longer on this computer.".into(),
        retryable: false,
        details: Default::default(),
    };
    failure
        .details
        .insert("attachment_id".into(), draft.id.to_storage().into());
    surface.apply_update(Update::SendFailed(failure));
    assert_eq!(surface.composer.text(), "look at this", "the text stays");
    assert_eq!(
        surface.strip()[0].state,
        DraftState::Failed { retryable: false }
    );
    assert!(surface.pending_user.is_none(), "no card is left pending");
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiAttachmentMissing))
    );
}

#[test]
fn a_send_that_fails_for_any_reason_gives_everything_back() {
    let (mut surface, chat, commands) = surface_with_agent_chat();
    let draft = ready_to_send(&mut surface, chat);
    assert!(surface.send_composer());
    sent_request(&commands);
    surface.apply_update(Update::SendFailed(Failure {
        code: "ai_worker_saturated".into(),
        message: "The AI service is busy. Try again.".into(),
        retryable: true,
        details: Default::default(),
    }));
    assert_eq!(surface.composer.text(), "look at this");
    assert_eq!(surface.strip()[0].id, draft.id);
    assert_eq!(
        surface.strip()[0].state,
        DraftState::Stored,
        "nothing named"
    );
    assert_eq!(
        surface.status.as_deref(),
        Some("The AI service is busy. Try again.")
    );

    // Sent again and accepted, nothing is held back any more.
    assert!(surface.send_composer());
    let request = sent_request(&commands);
    assert_eq!(request.attachment_ids, vec![draft.id]);
    surface.apply_update(Update::Accepted(koru_ai_wire::SendTurnAccepted {
        attempt_id: koru_ai_core::InferenceAttemptId::new(),
        user_message_id: koru_ai_core::MessageId::new(),
        assistant_message_id: koru_ai_core::MessageId::new(),
        replayed: false,
    }));
    assert!(surface.sent_message.is_none());
}

#[test]
fn a_send_the_queue_will_not_take_puts_the_message_back() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    let draft = ready_to_send(&mut surface, chat);
    // Fill the reader's queue with commands nobody is reading.
    while surface.queue_command(Command::Read(chat)) {}
    assert!(surface.send_composer());
    assert_eq!(surface.composer.text(), "look at this");
    assert_eq!(surface.strip()[0].id, draft.id);
    assert!(surface.pending_user.is_none());
    assert!(surface.sent_message.is_none());
}

#[test]
fn a_paste_with_the_picker_open_is_answered_at_once() {
    let mut surface = ChatSurface::new();
    surface.transcript = Some(agent_transcript(AiProviderId::OPENAI));
    surface.composer.arm_paste_attachment();
    surface.composer_key(
        &winit::keyboard::Key::Character("a".into()),
        Some("a"),
        Default::default(),
    );
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiAttachmentsAgentsOnly))
    );
    surface.status = None;
    surface.composer_key(
        &winit::keyboard::Key::Character("b".into()),
        Some("b"),
        Default::default(),
    );
    assert_eq!(
        surface.status, None,
        "nothing was left armed for a later key"
    );
}

#[test]
fn the_thumbnail_cache_keeps_the_most_recently_drawn_within_its_bound() {
    let mut cache = ThumbCache::default();
    let picture = || decode_thumbnail(&png(512, 512).bytes).unwrap();
    let ids: Vec<_> = (0..70).map(|_| ChatAttachmentId::new()).collect();
    for id in &ids {
        cache.ready(*id, picture());
        // The first stays in use, so it is never the one to go.
        assert!(cache.get(ids[0]).is_some());
    }
    assert!(cache.bytes() <= THUMB_CACHE_BYTES);
    assert!(cache.get(ids[0]).is_some());
    assert!(
        cache.get(ids[1]).is_none(),
        "the least recently drawn went first"
    );
    assert!(
        cache.wants(ids[1], Instant::now()),
        "and is fetched again when seen"
    );

    // A failure is retried, but not at once.
    let failed = ChatAttachmentId::new();
    let now = Instant::now();
    cache.failed(failed, now);
    assert!(!cache.wants(failed, now));
    assert!(cache.wants(failed, now + THUMB_RETRY));
}

#[test]
fn a_chat_switched_away_from_an_agent_drops_its_drafts() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    surface.add_draft(chat, Draft::pasted(png(2, 2), std::time::SystemTime::now()));
    let mut moved = surface.transcript.as_ref().unwrap().chat.clone();
    moved.current_model.provider = AiProviderId::parse(AiProviderId::OPENAI).unwrap();
    surface.apply_update(Update::ModelUpdated(moved, None));
    assert!(!surface.has_strip());
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(
            surface.lang,
            Key::AiAttachmentsRemovedForProvider
        ))
    );
}

#[test]
fn a_sent_messages_attachments_are_laid_out_as_pills() {
    let (mut surface, chat, commands) = surface_with_agent_chat();
    let message = koru_ai_core::Message {
        id: koru_ai_core::MessageId::new(),
        chat_id: chat,
        ordinal: 0,
        role: koru_ai_core::ChatRole::User,
        state: koru_ai_core::MessageState::Complete,
        markdown: String::new(),
        origin_message_id: None,
        provider: None,
        requested_model: None,
        resolved_model: None,
        error_class: None,
        created_at: Timestamp::from_millis(1),
        completed_at: Some(Timestamp::from_millis(1)),
    };
    let attachment = ChatAttachment {
        id: ChatAttachmentId::new(),
        message_id: Some(message.id),
        ordinal: Some(0),
        kind: AttachmentKind::Image,
        source: AttachmentSource::Clipboard,
        file_name: "shot.png".into(),
        media_type: "image/png".into(),
        byte_count: 10,
        dimensions: Some((300, 150)),
        origin: None,
        reference_path: None,
        created_at: Timestamp::from_millis(1),
    };
    let transcript = surface.transcript.as_mut().unwrap();
    transcript.messages.push(message);
    transcript.attachments.push(attachment.clone());
    surface.messages_dirty = true;
    surface.rebuild_messages(600.0);
    let layout = &surface.message_layouts[0];
    let mut expected = Tile::of(&attachment);
    expected.measure_chip(&mut TextEngine::new(), layout.wrap_width);
    assert_eq!(layout.attachments, vec![expected.clone()]);
    let (img_rects, img_h) = sent_image_tiles(
        &layout.attachments,
        layout.wrap_width,
        true,
        layout.display_scale,
    );
    assert_eq!(img_rects.len(), 1);
    assert_eq!(img_rects[0].0.w, 280.0);
    assert_eq!(img_rects[0].0.h, 140.0);
    assert_eq!(message_content_height(layout), img_h);
    assert_eq!(message_content_width(layout), img_rects[0].0.w);
    assert!(
        !layout.has_user_bubble(),
        "image-only message has no empty bubble"
    );

    // Drawn on screen, its thumbnail is asked for once — on the thumbnail
    // thread, never the reader's queue — and not again on the next draw.
    surface.request_thumbnails(&[(Rect::new(0.0, 0.0, 1.0, 1.0), Tile::of(&attachment))]);
    surface.request_thumbnails(&[(Rect::new(0.0, 0.0, 1.0, 1.0), Tile::of(&attachment))]);
    assert_eq!(surface.attachment_work.fetched, vec![attachment.id]);
    assert!(commands.try_iter().next().is_none());
    assert!(surface.attachment_deadline().is_some());
}

#[test]
fn a_thumbnail_decodes_to_a_bounded_brush() {
    let big = png(1_024, 256);
    let image = decode_thumbnail(&big.bytes).unwrap();
    assert_eq!((image.width, image.height), (512, 128));
    assert!(decode_thumbnail(b"not a picture").is_none());
}

#[test]
fn sent_image_previews_never_upscale_small_or_hidpi_images() {
    let tile = |w, h| Tile {
        id: ChatAttachmentId::new(),
        kind: AttachmentKind::Image,
        source: AttachmentSource::Clipboard,
        reference_path: None,
        size: Some((w, h)),
        name: "snip.png".into(),
        byte_count: 100,
        chip_width: 0.0,
    };

    // Small 120×80 image at 1× stays 120×80 (never enlarged to 280×187).
    let (rects, h) = sent_image_tiles(&[tile(120, 80)], 400.0, true, 1.0);
    assert_eq!((rects[0].0.w, rects[0].0.h, h), (120.0, 80.0, 80.0));

    // At 1.5× DPI, 300×150 physical pixels lay out at 200×100 logical (= 300×150 physical, 1:1).
    let (rects, _) = sent_image_tiles(&[tile(300, 150)], 400.0, true, 1.5);
    assert_eq!((rects[0].0.w, rects[0].0.h), (200.0, 100.0));

    // At 2× DPI, 120×80 physical pixels lay out at 60×40 logical (= 120×80 physical, 1:1).
    let (rects, _) = sent_image_tiles(&[tile(120, 80)], 400.0, true, 2.0);
    assert_eq!((rects[0].0.w, rects[0].0.h), (60.0, 40.0));

    // Large 1920×1080 image still shrinks to fit SENT_IMAGE_MAX_W / SENT_IMAGE_MAX_H.
    let (rects, _) = sent_image_tiles(&[tile(1920, 1080)], 400.0, true, 2.0);
    assert_eq!((rects[0].0.w, rects[0].0.h), (280.0, 158.0));

    // Very tiny 24×24 icon keeps a clickable minimum frame (36×36); drawing
    // centers the 24×24 pixels inside without upscaling.
    let (rects, _) = sent_image_tiles(&[tile(24, 24)], 400.0, true, 1.5);
    assert_eq!((rects[0].0.w, rects[0].0.h), (36.0, 36.0));
}

// ----- the viewer (R3) ------------------------------------------------------

fn viewer_picture(w: u32, h: u32) -> Option<(Arc<ViewerImage>, bytes::Bytes)> {
    let rgba = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
    let image = ViewerImage::from_rgba(rgba, (w, h)).unwrap();
    Some((Arc::new(image), bytes::Bytes::from_static(b"png bytes")))
}

/// A surface 900 × 600 with one sent picture's tile drawn at a known place.
fn surface_with_a_sent_picture() -> (ChatSurface, ChatId, Tile) {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    surface.set_viewport(Rect::new(0.0, 0.0, 900.0, 600.0));
    surface.conversation_hit_rect = Rect::new(0.0, 0.0, 900.0, 480.0);
    let tile = Tile {
        id: ChatAttachmentId::new(),
        kind: AttachmentKind::Image,
        source: AttachmentSource::Clipboard,
        reference_path: None,
        size: Some((300, 150)),
        name: "shot.png".into(),
        byte_count: 4_000,
        chip_width: 0.0,
    };
    surface.card_tile_hits = vec![(Rect::new(100.0, 100.0, 224.0, 112.0), tile.clone())];
    (surface, chat, tile)
}

#[test]
fn a_sent_folder_pill_opens_on_double_click() {
    let (mut surface, _chat, _picture) = surface_with_a_sent_picture();
    let folder = std::path::PathBuf::from("example-folder");
    let tile = Tile {
        id: ChatAttachmentId::new(),
        kind: AttachmentKind::Folder,
        source: AttachmentSource::Path,
        reference_path: Some(folder.to_string_lossy().into_owned()),
        size: None,
        name: "example-folder".into(),
        byte_count: 0,
        chip_width: 0.0,
    };
    surface.card_tile_hits = vec![(Rect::new(100.0, 100.0, 100.0, 24.0), tile)];

    assert!(surface.mouse_double_click(150.0, 112.0));
    assert!(!surface.viewer_open());
    assert!(!surface.mouse_double_click(250.0, 112.0));
}

/// A click on a sent picture fetches and decodes it off the window thread;
/// the viewer opens when it is ready, offering zoom, fit, copy, save,
/// *Open in external app* and close, and `Esc` takes it down.
#[test]
fn a_sent_picture_opens_in_the_viewer() {
    let (mut surface, chat, tile) = surface_with_a_sent_picture();
    assert!(surface.mouse_down(150.0, 150.0));
    assert_eq!(surface.attachment_work.viewer_fetched, vec![tile.id]);
    assert!(!surface.viewer_open(), "nothing until it is decoded");
    // A second click while it is on its way asks nothing more.
    surface.mouse_down(150.0, 150.0);
    assert_eq!(surface.attachment_work.viewer_fetched.len(), 1);

    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: tile.id,
        picture: viewer_picture(300, 150),
    });
    assert!(surface.maintain_attachments());
    assert!(surface.viewer_open());
    let semantics = surface.viewer_semantics(Lang::En).unwrap();
    assert_eq!(semantics.name, "shot.png");
    let actions: Vec<_> = semantics.buttons.iter().map(|b| b.action).collect();
    assert_eq!(
        actions,
        vec![
            ViewerAction::ZoomOut,
            ViewerAction::ZoomIn,
            ViewerAction::Fit,
            ViewerAction::Copy,
            ViewerAction::SaveAs,
            ViewerAction::OpenExternally,
            ViewerAction::Close
        ]
    );
    // Modal: a key is the viewer's, and Esc closes it.
    assert!(surface.key(
        &KeyPress::Named(winit::keyboard::NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    assert!(!surface.viewer_open());
}

#[test]
fn opening_bot_work_cancels_an_older_picture_decode() {
    let (mut surface, reply, _) = crate::bot_presentation::tests::bot_surface();
    let chat = surface.current_chat_id().unwrap();
    let id = ChatAttachmentId::new();
    surface.viewer_opening = Some((chat, id, "retained fixture.png".into()));
    let width = surface.conversation_rect().w;
    surface.rebuild_messages(width);
    assert!(surface.open_bot_work(reply));
    assert!(surface.viewer_opening.is_none());
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id,
        picture: viewer_picture(300, 150),
    });
    surface.maintain_attachments();
    assert!(!surface.viewer_open());
    assert!(surface.bot_work_open());
    assert!(
        !surface.bot_work_release(),
        "no modal press means no captured release"
    );
}

#[test]
fn a_sent_local_picture_reference_opens_in_the_viewer() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    surface.set_viewport(Rect::new(0.0, 0.0, 900.0, 600.0));
    let path = PathBuf::from("C:/Pictures/koru/headshot-reddit.jpg");
    let message = koru_ai_core::Message {
        id: koru_ai_core::MessageId::new(),
        chat_id: chat,
        ordinal: 0,
        role: koru_ai_core::ChatRole::User,
        state: koru_ai_core::MessageState::Complete,
        markdown: "See this picture".into(),
        origin_message_id: None,
        provider: None,
        requested_model: None,
        resolved_model: None,
        error_class: None,
        created_at: Timestamp::from_millis(1),
        completed_at: Some(Timestamp::from_millis(1)),
    };
    let tile_id = ChatAttachmentId::new();
    let attachment = ChatAttachment {
        id: tile_id,
        message_id: Some(message.id),
        ordinal: Some(0),
        kind: AttachmentKind::File,
        source: AttachmentSource::Path,
        file_name: "headshot-reddit.jpg".into(),
        media_type: "image/jpeg".into(),
        byte_count: 0,
        dimensions: None,
        origin: None,
        reference_path: Some(path.to_string_lossy().into_owned()),
        created_at: Timestamp::from_millis(1),
    };
    let transcript = surface.transcript.as_mut().unwrap();
    transcript.messages.push(message);
    transcript.attachments.push(attachment);
    surface.messages_dirty = true;
    surface.draw(&mut Scene::new(), Affine::IDENTITY);
    let rect = surface
        .card_tile_hits
        .iter()
        .find(|(_, tile)| tile.id == tile_id)
        .expect("sent picture pill is drawn")
        .0;

    assert!(surface.mouse_down(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5));
    assert_eq!(surface.attachment_work.viewer_fetched, vec![tile_id]);
    assert_eq!(surface.attachment_work.viewer_paths, vec![Some(path)]);
    assert!(surface.take_attachment_open_request().is_none());
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: tile_id,
        picture: viewer_picture(300, 150),
    });
    assert!(surface.maintain_attachments());
    assert!(surface.viewer_open());
}

/// The viewer's copy puts the picture on the clipboard through the worker,
/// and its save hands the host the file as it was sent, under its name, for
/// the *Save as…* dialog. A right-click on the picture opens the same two as
/// a menu; one off it opens nothing, and neither closes the viewer.
#[test]
fn a_picture_in_the_viewer_copies_saves_and_answers_a_right_click() {
    let (mut surface, chat, tile) = surface_with_a_sent_picture();
    surface.open_picture(chat, &tile, None);
    let (picture, bytes) = viewer_picture(300, 150).unwrap();
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: tile.id,
        picture: Some((picture, bytes.clone())),
    });
    surface.maintain_attachments();

    assert!(surface.viewer_act(ViewerAction::Copy));
    assert_eq!(surface.attachment_work.copied, vec![(300, 150)]);
    assert!(
        surface.take_diagram_copy().is_none(),
        "not a diagram's copy"
    );

    assert!(surface.viewer_act(ViewerAction::SaveAs));
    assert_eq!(
        surface.take_picture_save(),
        Some(("shot.png".to_string(), bytes))
    );
    assert!(surface.take_picture_save().is_none(), "asked once");
    assert!(surface.take_diagram_save().is_none());

    // A right-click on the picture: the viewer's menu, the viewer still up.
    let rect = surface.viewer.as_ref().unwrap().viewer.picture_rect();
    let (x, y) = (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    let (sx, sy) = match surface.viewer_lift {
        Some(lift) => (x - lift.origin.0, y - lift.origin.1),
        None => (x + surface.viewport.x, y + surface.viewport.y),
    };
    assert!(surface.context_menu(sx, sy));
    let open = &surface.viewer.as_ref().unwrap().viewer;
    assert!(open.menu_open());
    assert_eq!(
        open.menu_rows_open()
            .unwrap()
            .iter()
            .map(|row| row.action)
            .collect::<Vec<_>>(),
        vec![ViewerAction::Copy, ViewerAction::SaveAs]
    );
    assert!(surface.response_menu.is_none(), "not the reply's menu");
    // Esc closes the menu first, then the viewer.
    let esc = KeyPress::Named(winit::keyboard::NamedKey::Escape);
    assert!(surface.key(&esc, None, ModifiersState::empty()));
    assert!(surface.viewer_open());
    assert!(surface.key(&esc, None, ModifiersState::empty()));
    assert!(!surface.viewer_open());
    assert!(
        !surface.viewer_context_menu(sx, sy),
        "with no viewer the right-click is the chat's"
    );
}

/// *Open in external app* hands the original's bytes to a helper thread
/// under the file's name; a type with no app says so on the status line.
#[test]
fn open_in_external_app_hands_over_the_original() {
    let (mut surface, chat, tile) = surface_with_a_sent_picture();
    surface.open_picture(chat, &tile, None);
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: tile.id,
        picture: viewer_picture(300, 150),
    });
    surface.maintain_attachments();
    assert!(surface.viewer_act(ViewerAction::OpenExternally));
    assert_eq!(
        surface.attachment_work.opened,
        vec![(tile.id, "shot.png".to_string(), koru_window::OpenAs::AsIs)]
    );
    assert!(
        surface.viewer_open(),
        "opening elsewhere keeps the viewer up"
    );
    surface.attachment_work.inject(Event::Opened {
        failed: Some(Key::AiOpenNoApp),
    });
    surface.maintain_attachments();
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiOpenNoApp))
    );
}

/// A picture that cannot be read or decoded opens nothing and says so; one
/// that arrives after the person moved to another chat opens nothing.
#[test]
fn a_picture_that_cannot_be_shown_says_so_and_a_late_one_is_dropped() {
    let (mut surface, chat, tile) = surface_with_a_sent_picture();
    surface.open_picture(chat, &tile, None);
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: tile.id,
        picture: None,
    });
    surface.maintain_attachments();
    assert!(!surface.viewer_open());
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(surface.lang, Key::AiViewerDecodeFailed))
    );

    let other = ChatId::new();
    surface.open_picture(other, &tile, None);
    surface.attachment_work.inject(Event::ViewerReady {
        chat: other,
        id: tile.id,
        picture: viewer_picture(300, 150),
    });
    surface.maintain_attachments();
    assert!(!surface.viewer_open(), "not the chat on screen");
}

/// Lifted to the window, the viewer lays itself out over the whole window
/// and reads a press in the surface's coordinates as the window's: a press
/// on the dimmed window outside the surface closes it on release.
#[test]
fn a_lifted_viewer_takes_the_window() {
    let (mut surface, chat, tile) = surface_with_a_sent_picture();
    surface.open_picture(chat, &tile, None);
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: tile.id,
        picture: viewer_picture(300, 150),
    });
    surface.maintain_attachments();
    surface.set_viewer_lift(Some(ViewerLift {
        origin: (100.0, 50.0),
        size: (1_400.0, 900.0),
    }));
    assert_eq!(surface.viewer_viewport(), (1_400.0, 900.0));
    let semantics = surface.viewer_semantics(Lang::En).unwrap();
    assert_eq!(semantics.bounds, Rect::new(0.0, 0.0, 1_400.0, 900.0));
    // (-90, -40) in the surface is (10, 10) in the window: the scrim.
    assert!(surface.mouse_down(-90.0, -40.0));
    assert!(surface.viewer_open(), "a press closes on its release");
    assert!(surface.mouse_up());
    assert!(!surface.viewer_open());
}

/// A picture in the strip opens from its own bytes on double-click while it
/// is still being stored; the × still takes it out rather than opening it.
#[test]
fn a_draft_picture_opens_from_its_own_bytes() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    let draft = Draft::pasted(png(8, 4), std::time::SystemTime::now());
    surface.add_draft(chat, draft.clone());
    surface.composer_rect();
    let composer = surface.composer_hit_rect;
    let rect = surface
        .chip_band
        .chip_rect(
            0,
            composer.x + COMPOSER_PAD_X,
            composer.y + COMPOSER_PAD_TOP,
        )
        .unwrap();
    assert_eq!(rect.w, COMPOSER_IMAGE_SIZE);
    assert_eq!(rect.h, COMPOSER_IMAGE_SIZE);
    assert!(surface.mouse_down(rect.x + 4.0, rect.y + rect.h - 4.0));
    assert!(surface.attachment_work.viewer_fetched.is_empty());
    assert!(surface.mouse_double_click(rect.x + 4.0, rect.y + rect.h - 4.0));
    assert_eq!(surface.attachment_work.viewer_fetched, vec![draft.id]);
    let cross = image_remove_rect(rect);
    surface.strip_mouse_down(cross.x + 2.0, cross.y + 2.0);
    assert!(!surface.has_strip());
    assert_eq!(surface.attachment_work.viewer_fetched.len(), 1);
}

#[test]
fn sent_image_sits_right_aligned_above_the_user_bubble() {
    let (mut surface, _chat, _commands) = surface_with_agent_chat();
    let message = koru_ai_core::Message {
        id: koru_ai_core::MessageId::new(),
        chat_id: surface.current_chat_id().unwrap(),
        ordinal: 0,
        role: koru_ai_core::ChatRole::User,
        state: koru_ai_core::MessageState::Complete,
        markdown: "How should this be named?".into(),
        origin_message_id: None,
        provider: None,
        requested_model: None,
        resolved_model: None,
        error_class: None,
        created_at: Timestamp::from_millis(1),
        completed_at: Some(Timestamp::from_millis(1)),
    };
    let attachment = ChatAttachment {
        id: ChatAttachmentId::new(),
        message_id: Some(message.id),
        ordinal: Some(0),
        kind: AttachmentKind::Image,
        source: AttachmentSource::Clipboard,
        file_name: "shot.png".into(),
        media_type: "image/png".into(),
        byte_count: 10,
        dimensions: Some((600, 300)),
        origin: None,
        reference_path: None,
        created_at: Timestamp::from_millis(1),
    };
    let transcript = surface.transcript.as_mut().unwrap();
    transcript.messages.push(message);
    transcript.attachments.push(attachment);
    surface.messages_dirty = true;
    surface.rebuild_messages(600.0);

    let layout = &surface.message_layouts[0];
    assert!(layout.has_user_bubble());
    let img_h = layout.user_images_height();
    assert_eq!(img_h, 140.0);
    assert_eq!(layout.user_bubble_offset(), img_h + IMAGE_BUBBLE_GAP);

    let area = Rect::new(0.0, 0.0, 600.0, 600.0);
    let total_h = crate::usage::message_height(layout);
    let bubble = crate::message_card(area, 20.0, total_h, layout);
    assert_eq!(bubble.y, 20.0 + img_h + IMAGE_BUBBLE_GAP);
    assert_eq!(bubble.x + bubble.w, area.x + area.w);
    let (img_rects, _) = sent_image_tiles(
        &layout.attachments,
        layout.wrap_width,
        true,
        layout.display_scale,
    );
    let img_origin_x = area.x + area.w - layout.wrap_width;
    assert_eq!(
        img_origin_x + img_rects[0].0.x + img_rects[0].0.w,
        area.x + area.w
    );
}

#[test]
fn a_folder_chip_opens_its_local_folder_on_double_click() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    let folder = PathBuf::from("C:/Users/someone/Desktop/bots");
    let draft = Draft::reference(folder.clone(), AttachmentKind::Folder);
    assert!(matches!(draft.double_click_target(), Some(StripOpen::Folder(path)) if path == folder));
    surface.strips.push(chat, draft);
    surface.composer_rect();
    let composer = surface.composer_hit_rect;
    let rect = surface
        .chip_band
        .chip_rect(
            0,
            composer.x + COMPOSER_PAD_X,
            composer.y + COMPOSER_PAD_TOP,
        )
        .unwrap();
    assert!(surface.mouse_down(rect.x + 4.0, rect.y + rect.h - 4.0));
    assert!(surface.mouse_double_click(rect.x + 4.0, rect.y + rect.h - 4.0));
    assert_eq!(
        surface.strip().len(),
        1,
        "opening keeps the folder attached"
    );
}

#[test]
fn a_referenced_png_file_opens_in_the_image_viewer() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    let path = PathBuf::from("C:/Users/someone/Desktop/Bots -- exported-2x.png");
    let draft = Draft::reference(path.clone(), AttachmentKind::File);
    surface.strips.push(chat, draft.clone());
    surface.composer_rect();
    let composer = surface.composer_hit_rect;
    let rect = surface
        .chip_band
        .chip_rect(
            0,
            composer.x + COMPOSER_PAD_X,
            composer.y + COMPOSER_PAD_TOP,
        )
        .unwrap();
    let (x, y) = (rect.x + 4.0, rect.y + rect.h - 4.0);
    assert!(surface.mouse_down(x, y));
    assert!(surface.attachment_work.viewer_fetched.is_empty());
    assert!(surface.mouse_double_click(x, y));
    assert_eq!(surface.attachment_work.viewer_fetched, vec![draft.id]);
    assert_eq!(surface.attachment_work.viewer_paths, vec![Some(path)]);
}

// ----- allowed files (R4) ---------------------------------------------------

fn path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from("C:/Users/someone/Desktop").join(name)
}

/// The allowlist sorts a paste of files by name: allowed types become
/// drafts, refused ones are named on one line — by extension, or by name
/// when they have none.
#[test]
fn a_paste_of_files_attaches_the_allowed_ones_and_names_the_rest() {
    let (allowed, refused) = sort_by_allowlist(vec![
        path("report.pdf"),
        path("setup.exe"),
        path("main.rs"),
        path("archive.zip"),
        path("Makefile"),
        path("notes"),
    ]);
    assert_eq!(
        allowed,
        vec![path("report.pdf"), path("main.rs"), path("Makefile")]
    );
    assert_eq!(refused, vec![".exe", ".zip", "notes"]);
    assert_eq!(
        refused_line(&refused[..1], Lang::En).as_deref(),
        Some(".exe files can\u{2019}t be attached.")
    );
    assert_eq!(
        refused_line(&refused, Lang::En).as_deref(),
        Some("3 files weren\u{2019}t attached: .exe, .zip, notes.")
    );
    assert_eq!(refused_line(&[], Lang::En), None);

    let (mut surface, chat, _commands) = surface_with_agent_chat();
    surface.on_clipboard(Ok(koru_clipboard::AttachmentPayload::Files(vec![
        path("report.pdf"),
        path("shot.PNG"),
        path("evil.exe"),
    ])));
    let strip = surface.strips.get(chat);
    assert_eq!(strip.len(), 2);
    assert_eq!(strip[0].kind, AttachmentKind::File);
    assert_eq!(strip[0].path, Some(path("report.pdf")));
    assert_eq!(
        strip[1].kind,
        AttachmentKind::Image,
        "a picture by its name"
    );
    assert_eq!(strip[1].state, DraftState::Storing);
    assert_eq!(
        surface.status.as_deref(),
        Some(".exe files can\u{2019}t be attached.")
    );
}

/// A copied file's size is learned when it is stored: the chip shows it,
/// and a copied picture asks for the thumbnail the service made.
#[test]
fn a_stored_file_learns_its_size_and_a_copied_picture_its_thumbnail() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    let pdf = Draft::from_path(path("report.pdf"), AttachmentSource::Clipboard);
    let shot = Draft::from_path(path("shot.png"), AttachmentSource::Clipboard);
    surface.add_draft(chat, pdf.clone());
    surface.add_draft(chat, shot.clone());
    let attachment = |draft: &Draft, kind, bytes| ChatAttachment {
        id: draft.id,
        message_id: None,
        ordinal: None,
        kind,
        source: AttachmentSource::Clipboard,
        file_name: draft.file_name.clone(),
        media_type: "application/octet-stream".into(),
        byte_count: bytes,
        dimensions: (kind == AttachmentKind::Image).then_some((40, 20)),
        origin: None,
        reference_path: None,
        created_at: Timestamp::from_millis(1),
    };
    surface.attachment_work.inject(Event::Stored {
        chat,
        id: pdf.id,
        result: Ok(attachment(&pdf, AttachmentKind::File, 2_400_000)),
    });
    surface.attachment_work.inject(Event::Stored {
        chat,
        id: shot.id,
        result: Ok(attachment(&shot, AttachmentKind::Image, 9_000)),
    });
    surface.maintain_attachments();
    let strip = surface.strips.get(chat);
    assert_eq!(strip[0].byte_count, 2_400_000);
    assert_eq!(strip[0].tile().byte_count, 2_400_000);
    assert_eq!(strip[0].path, None, "the file is not read again");
    assert_eq!(surface.attachment_work.fetched, vec![shot.id]);
}

/// A file that could not be read is red with its own line and can be tried
/// again from its path; one over 20 MB is red and cannot.
#[test]
fn an_unreadable_file_is_red_and_retried_from_its_path() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    let draft = Draft::from_path(path("gone.pdf"), AttachmentSource::Clipboard);
    surface.add_draft(chat, draft.clone());
    surface.attachment_work.inject(Event::Stored {
        chat,
        id: draft.id,
        result: Err(Failure {
            code: UNREADABLE.into(),
            message: String::new(),
            retryable: true,
            details: Default::default(),
        }),
    });
    surface.maintain_attachments();
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(Lang::En, Key::AiAttachmentUnreadable))
    );
    assert_eq!(
        surface.strips.get(chat)[0].state,
        DraftState::Failed { retryable: true }
    );
    assert!(surface.strips.get(chat)[0].can_retry());
    let (line, retryable) = failure_line(
        &Failure {
            code: attachment_codes::TOO_LARGE.into(),
            message: String::new(),
            retryable: false,
            details: Default::default(),
        },
        Lang::En,
    );
    assert_eq!(line, koru_i18n::t(Lang::En, Key::AiAttachmentTooLarge));
    assert!(!retryable);
}

/// Copied files' sizes are known only once stored, so the send checks the
/// message's total again.
#[test]
fn a_send_over_the_messages_total_is_held() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    for name in ["a.pdf", "b.pdf", "c.pdf"] {
        let mut draft = Draft::from_path(path(name), AttachmentSource::Clipboard);
        draft.state = DraftState::Stored;
        draft.byte_count = 18 * 1024 * 1024;
        surface.strips.push(chat, draft);
    }
    assert!(surface.take_attachments_for_send(chat).is_none());
    assert_eq!(
        surface.status.as_deref(),
        Some(koru_i18n::t(Lang::En, Key::AiAttachmentLimit))
    );
    assert_eq!(surface.strips.get(chat).len(), 3, "nothing was taken");
}

/// A sent file requests a host preview; a draft still being stored stays inert.
#[test]
fn a_sent_file_requests_an_in_window_preview() {
    let (mut surface, chat, _tile) = surface_with_a_sent_picture();
    let chip = |name: &str| Tile {
        id: ChatAttachmentId::new(),
        kind: AttachmentKind::File,
        source: AttachmentSource::Clipboard,
        reference_path: None,
        size: None,
        name: name.into(),
        byte_count: 10,
        chip_width: 0.0,
    };
    let (pdf, source) = (chip("report.pdf"), chip("main.rs"));
    surface.card_tile_hits = vec![
        (Rect::new(100.0, 100.0, 168.0, 112.0), pdf.clone()),
        (Rect::new(300.0, 100.0, 168.0, 112.0), source.clone()),
    ];
    assert!(surface.mouse_down(150.0, 150.0));
    let pdf_request = surface.take_attachment_open_request().unwrap();
    assert_eq!(pdf_request.id, pdf.id);
    assert_eq!(pdf_request.preview, AttachmentPreview::Unsupported);
    assert!(surface.mouse_down(350.0, 150.0));
    let source_request = surface.take_attachment_open_request().unwrap();
    assert_eq!(source_request.id, source.id);
    assert_eq!(source_request.preview, AttachmentPreview::Text);
    assert!(!surface.viewer_open(), "a file has no viewer");
    assert!(surface.attachment_work.viewer_fetched.is_empty());

    let mut storing = Draft::from_path(path("late.pdf"), AttachmentSource::Clipboard);
    storing.state = DraftState::Storing;
    surface.strips.push(chat, storing);
    surface.composer_rect();
    let composer = surface.composer_hit_rect;
    let rect = surface
        .chip_band
        .chip_rect(
            0,
            composer.x + COMPOSER_PAD_X,
            composer.y + COMPOSER_PAD_TOP,
        )
        .unwrap();
    surface.strip_mouse_down(rect.x + 4.0, rect.y + rect.h - 4.0);
    assert!(surface.take_attachment_open_request().is_none());
}

/// **A message's pictures step in the viewer** (Steven, 2026-11-25: "go
/// back and forward to see the two images"): a click on one opens it as
/// one of the message's pictures; *next* fetches the other the same way,
/// and it opens in its place, the viewer saying which of the two it is.
#[test]
fn a_messages_pictures_step_back_and_forward_in_the_viewer() {
    let (mut surface, chat, first) = surface_with_a_sent_picture();
    let second = Tile {
        id: ChatAttachmentId::new(),
        name: "second.png".into(),
        ..first.clone()
    };
    // The person's message that carried both.
    let card = surface.user_card("two shots", vec![first.clone(), second.clone()], 600.0);
    surface.message_layouts.push(card);

    assert!(surface.mouse_down(150.0, 150.0));
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: first.id,
        picture: viewer_picture(300, 150),
    });
    surface.maintain_attachments();
    let gallery = |surface: &ChatSurface| surface.viewer.as_ref().unwrap().viewer.gallery();
    assert_eq!(gallery(&surface), Some((0, 2)));

    assert!(surface.viewer_act(ViewerAction::Next));
    assert_eq!(
        surface.attachment_work.viewer_fetched,
        vec![first.id, second.id],
        "the next picture is fetched as the first was"
    );
    assert!(
        surface.viewer_open(),
        "the first stays up until it is ready"
    );
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: second.id,
        picture: viewer_picture(200, 100),
    });
    surface.maintain_attachments();
    assert_eq!(gallery(&surface), Some((1, 2)));
    assert_eq!(
        surface.viewer_semantics(Lang::En).unwrap().name,
        "second.png"
    );
    assert!(
        surface.viewer_act(ViewerAction::Next),
        "no further: handled"
    );
    assert_eq!(surface.attachment_work.viewer_fetched.len(), 2);

    assert!(surface.key(
        &KeyPress::Named(winit::keyboard::NamedKey::ArrowLeft),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(
        surface.attachment_work.viewer_fetched.last(),
        Some(&first.id)
    );

    // Closed, the gallery goes with it: a picture opened on its own later
    // is not one of these.
    surface.viewer_act(ViewerAction::Close);
    assert!(surface.viewer_gallery.0.is_empty());
}

/// **The composer's pictures step too**: a picture opened from the strip is
/// one of every picture attached there, a folder among them left out, and
/// *next* opens the one after it from its own file.
#[test]
fn the_composers_pictures_step_in_the_viewer() {
    let (mut surface, chat, _commands) = surface_with_agent_chat();
    let first = PathBuf::from("C:/Users/someone/Desktop/first.png");
    let second = PathBuf::from("C:/Users/someone/Desktop/second.png");
    let a = Draft::reference(first.clone(), AttachmentKind::File);
    let folder = Draft::reference(
        PathBuf::from("C:/Users/someone/Desktop"),
        AttachmentKind::Folder,
    );
    let b = Draft::reference(second.clone(), AttachmentKind::File);
    surface.strips.push(chat, a.clone());
    surface.strips.push(chat, folder);
    surface.strips.push(chat, b.clone());
    surface.composer_rect();
    let composer = surface.composer_hit_rect;
    let rect = surface
        .chip_band
        .chip_rect(
            0,
            composer.x + COMPOSER_PAD_X,
            composer.y + COMPOSER_PAD_TOP,
        )
        .unwrap();
    let (x, y) = (rect.x + 4.0, rect.y + rect.h - 4.0);
    assert!(surface.mouse_down(x, y));
    assert!(surface.mouse_double_click(x, y));
    surface.attachment_work.inject(Event::ViewerReady {
        chat,
        id: a.id,
        picture: viewer_picture(300, 150),
    });
    surface.maintain_attachments();
    assert_eq!(
        surface.viewer.as_ref().unwrap().viewer.gallery(),
        Some((0, 2)),
        "two pictures; the folder is not one"
    );
    assert!(surface.viewer_act(ViewerAction::Next));
    assert_eq!(surface.attachment_work.viewer_fetched, vec![a.id, b.id]);
    assert_eq!(
        surface.attachment_work.viewer_paths,
        vec![Some(first), Some(second)]
    );
}

/// **A question from the Launcher waits for its picture**: both go together,
/// once the picture is stored.
#[test]
fn a_question_is_sent_with_the_picture_that_was_brought() {
    for brought in [
        Brought::Picture(png(8, 4)),
        Brought::PictureFile("0b1c.png".into()),
    ] {
        let (mut surface, chat, commands) = surface_with_agent_chat();
        surface.hand_words("what is this?", true);
        surface.bring(brought);
        assert!(surface.maintain_brought());
        let now = Instant::now();
        surface.maintain_asked(now);
        assert!(
            !commands
                .try_iter()
                .any(|one| matches!(one, Command::Send(_)))
        );

        let [draft] = surface.strip() else {
            panic!("one picture is attached");
        };
        let draft = draft.clone();
        assert!(draft.file_name.starts_with("screenshot-"), "never its id");
        surface.attachment_work.inject(stored(chat, &draft));
        surface.maintain_attachments();
        assert!(surface.maintain_asked(now));
        let sent = commands.iter().find_map(|command| match command {
            Command::Send(request) => Some(request),
            _ => None,
        });
        let sent = sent.expect("both go");
        assert_eq!(sent.markdown, "what is this?");
        assert_eq!(sent.attachment_ids, [draft.id]);
    }
}

/// The chat cannot look at it: nothing is sent without it, and the words are
/// still there.
#[test]
fn a_chat_that_takes_no_files_keeps_the_question() {
    let mut surface = ChatSurface::new();
    let (reader, commands, _updates) = Reader::test_pair();
    surface.reader = Some(reader);
    surface.transcript = Some(agent_transcript(AiProviderId::OPENAI));
    surface.hand_words("what is this?", true);
    surface.bring(Brought::Files(vec![path("plan.pdf")]));
    surface.maintain_brought();
    surface.maintain_asked(Instant::now());
    assert!(
        !commands
            .try_iter()
            .any(|one| matches!(one, Command::Send(_)))
    );
    assert_eq!(surface.composer.text(), "what is this?");
    assert!(surface.status.is_some());
}
