// SPDX-License-Identifier: MPL-2.0

use koru_ai_core::{AiSurface, AiUsage, AttemptStatus, UsageReport, UsageTotals};
use koru_draw::theme::role;
use koru_i18n::{Key, Lang};

use crate::{ACTION_H, MessageLayout, USAGE_GAP};

pub(crate) fn message_height(message: &MessageLayout) -> f32 {
    // A tool-only response has folded all its words into the work header.
    // Its receipt follows that header directly; an empty text layout, padding
    // and an invisible action strip must not leave a second blank card there.
    if message.folded_empty_answer() && message.usage.is_none() && message.sources.is_none() {
        return 0.0;
    }
    let actions = if message.role == koru_ai_core::ChatRole::Assistant
        && message.id.is_some()
        && message.state.is_terminal()
        && !message.folded_empty_answer()
        && !message.side_actions
    {
        ACTION_H + 8.0
    } else {
        0.0
    };
    let usage = message
        .usage
        .as_ref()
        .map_or(0.0, |_| role::hint().metrics.line_height + USAGE_GAP);
    let sources = message
        .sources
        .as_ref()
        .map_or(0.0, |sources| sources.layout.height() + USAGE_GAP);
    if message.role == koru_ai_core::ChatRole::User
        && !message.has_user_bubble()
        && message.user_images_height() > 0.0
    {
        return message.user_images_height() + usage + sources + actions;
    }
    message.user_bubble_offset()
        + message_content_height(message)
        + usage
        + sources
        + message.padding_y() * 2.0
        + actions
}

pub(crate) fn message_content_height(message: &MessageLayout) -> f32 {
    if message.folded_empty_answer() {
        return 0.0;
    }
    let header = message.external_header_height();
    let body = if message.role == koru_ai_core::ChatRole::User && !message.attachments.is_empty() {
        if !message.has_user_bubble() {
            message.user_images_height()
        } else {
            // Sent images sit above the bubble; only non-image pills live inside it.
            let (_, pills) =
                crate::attachments::non_image_tiles(&message.attachments, message.wrap_width);
            if message.display.trim().is_empty() {
                pills
            } else if pills > 0.0 {
                message.layout.height() + crate::attachments::TILE_GAP + pills
            } else {
                message.layout.height()
            }
        }
    } else if !message.attachments.is_empty() {
        // The person's own words, then their attachment pills; a message
        // of attachments only is its pill row alone.
        let (_, tiles) = crate::attachments::card_tiles(&message.attachments, message.wrap_width);
        if message.display.trim().is_empty() {
            tiles
        } else {
            message.layout.height() + crate::attachments::TILE_GAP + tiles
        }
    } else if message.blocks.is_empty() {
        if message.state == koru_ai_core::MessageState::Pending && message.markdown.is_empty() {
            role::ui().metrics.line_height
        } else {
            message.layout.height()
        }
    } else {
        let last = message.blocks.len().saturating_sub(1);
        message
            .blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                block.height() + if index < last { block.gap_after() } else { 0.0 }
            })
            .sum::<f32>()
    };
    header + body
}

/// Format the quiet, per-response usage line shown below an assistant reply.
pub(crate) fn usage_line(usage: &AiUsage, lang: Lang) -> Option<String> {
    match (usage.prompt_tokens, usage.completion_tokens) {
        (Some(prompt), Some(completion)) => {
            let prompt = compact(prompt);
            let completion = compact(completion);
            if let Some(reasoning) = usage.reasoning_tokens.filter(|&tokens| tokens > 0) {
                let reasoning = compact(reasoning);
                Some(koru_i18n::fill(
                    koru_i18n::t(lang, Key::AiUsageInOutReasoning),
                    &[&prompt, &completion, &reasoning],
                ))
            } else {
                Some(koru_i18n::fill(
                    koru_i18n::t(lang, Key::AiUsageInOut),
                    &[&prompt, &completion],
                ))
            }
        }
        _ => usage.total_tokens.map(|total| {
            let total = compact(total);
            koru_i18n::fill(koru_i18n::t(lang, Key::AiUsageTotalTokens), &[&total])
        }),
    }
}

pub(crate) fn compact(n: u64) -> String {
    if n < 1_000 {
        return n.to_string();
    }
    if n < 10_000 {
        return decimal_unit(n, 1_000, "k");
    }
    if n < 1_000_000 {
        return format!("{}k", (n + 500) / 1_000);
    }
    if n < 10_000_000 {
        return decimal_unit(n, 1_000_000, "M");
    }
    format!("{}M", n.saturating_add(500_000) / 1_000_000)
}

fn decimal_unit(n: u64, divisor: u64, suffix: &str) -> String {
    let tenths = n.saturating_mul(10).saturating_add(divisor / 2) / divisor;
    if tenths.is_multiple_of(10) {
        format!("{}{suffix}", tenths / 10)
    } else {
        format!("{}.{:01}{suffix}", tenths / 10, tenths % 10)
    }
}

pub(crate) fn format_usage_report(report: &UsageReport) -> String {
    let mut text = String::from(
        "Usage — private and local\nNo provider call or product telemetry. Monetary cost is not estimated.\n\nCurrent chat\n",
    );
    match &report.current_chat {
        Some(totals) => push_usage_totals(&mut text, totals),
        None => text.push_str("Unavailable\n"),
    }
    text.push_str("\nAll usage\n");
    if report.groups.is_empty() {
        text.push_str("No retained usage.\n");
    }
    for group in &report.groups {
        let surface = match group.surface {
            // Usage kept from the retired Koru AI window.
            AiSurface::Standalone => "standalone",
            AiSurface::ContextPane => "context pane",
        };
        text.push_str(&format!(
            "\n{} · {} · {} / {} · effort {} · {} · prompt {}\n",
            group.utc_day,
            surface,
            group.provider,
            group.model,
            group.reasoning.as_token(),
            attempt_status_label(group.status),
            group.prompt_template_version,
        ));
        push_usage_totals(&mut text, &group.totals);
    }
    text
}

fn push_usage_totals(text: &mut String, totals: &UsageTotals) {
    text.push_str(&format!(
        "Attempts: {} ({} with provider-reported usage)",
        totals.attempts, totals.attempts_with_reported_usage
    ));
    if totals.web_search_calls > 0 {
        text.push_str(&format!(" · {} web searches", totals.web_search_calls));
    }
    text.push('\n');
    text.push_str(&format!(
        "Tokens: prompt {} · cached {} · completion {} · reasoning {} · total {}\n",
        optional_usage(totals.prompt_tokens),
        optional_usage(totals.cached_prompt_tokens),
        optional_usage(totals.completion_tokens),
        optional_usage(totals.reasoning_tokens),
        optional_usage(totals.total_tokens),
    ));
    text.push_str(&format!(
        "Sizes: request {} B · context {} B · messages {} · documents {} · chat blocks {}\n",
        optional_usage(totals.request_payload_bytes),
        totals.context_payload_bytes,
        totals.message_count,
        totals.context_document_count,
        totals.context_message_block_count,
    ));
    text.push_str(&format!(
        "Average timing: context {} ms · provider start {} ms · first token {} ms · generation {} ms · total {} ms\n",
        optional_usage(totals.average_context_assembly_ms),
        optional_usage(totals.average_provider_start_ms),
        optional_usage(totals.average_time_to_first_token_ms),
        optional_usage(totals.average_generation_ms),
        optional_usage(totals.average_total_ms),
    ));
    text.push_str(&format!(
        "Current feedback: {} good · {} bad\n",
        totals.good_feedback, totals.bad_feedback
    ));
}

fn optional_usage(value: Option<u64>) -> String {
    value.map_or_else(|| "unavailable".into(), |value| value.to_string())
}

fn attempt_status_label(status: AttemptStatus) -> &'static str {
    match status {
        AttemptStatus::Pending => "pending",
        AttemptStatus::Streaming => "streaming",
        AttemptStatus::Complete => "complete",
        AttemptStatus::Interrupted => "interrupted",
        AttemptStatus::Failed => "failed",
        AttemptStatus::Cancelled => "cancelled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use koru_ai_core::{
        AiError, AiErrorClass, AiProviderId, Chat, ChatId, ChatRole, Message, MessageId,
        MessageState, ModelSelection, ReasoningChoice, Timestamp, UsageSource,
    };
    use koru_ai_wire::{
        AI_STREAM_VERSION, ChatTranscript, MessageUsage, PublicAiEvent, ReportedContextUsage,
        StreamEvent,
    };
    use winit::keyboard::{Key as WinitKey, ModifiersState, NamedKey};

    use crate::ChatSurface;
    use crate::reader::{Command, Reader, Update};

    fn usage(
        prompt_tokens: Option<u64>,
        completion_tokens: Option<u64>,
        reasoning_tokens: Option<u64>,
        total_tokens: Option<u64>,
    ) -> AiUsage {
        AiUsage {
            prompt_tokens,
            cached_prompt_tokens: None,
            completion_tokens,
            reasoning_tokens,
            total_tokens,
            source: UsageSource::ProviderReported,
        }
    }

    fn transcript() -> ChatTranscript {
        let now = Timestamp::from_millis(1);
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

    fn event(event: PublicAiEvent) -> Update {
        Update::Event(StreamEvent {
            version: AI_STREAM_VERSION,
            sequence: 1,
            event,
        })
    }

    fn send_question(surface: &mut ChatSurface) {
        assert!(surface.key(
            &WinitKey::Character("h".into()),
            Some("hello"),
            ModifiersState::empty(),
        ));
        assert!(surface.key(
            &WinitKey::Named(NamedKey::Enter),
            None,
            ModifiersState::empty(),
        ));
    }

    #[test]
    fn compact_token_counts_follow_the_badge_scale() {
        for (value, expected) in [
            (999, "999"),
            (1_200, "1.2k"),
            (2_000, "2k"),
            (35_000, "35k"),
            (1_200_000, "1.2M"),
        ] {
            assert_eq!(compact(value), expected);
        }
    }

    #[test]
    fn response_usage_line_selects_the_available_shape() {
        assert_eq!(
            usage_line(
                &usage(Some(1_200), Some(340), Some(210), Some(1_750)),
                Lang::En,
            )
            .as_deref(),
            Some("1.2k in · 340 out · 210 reasoning")
        );
        assert_eq!(
            usage_line(
                &usage(Some(2_000), Some(800), Some(0), Some(2_800)),
                Lang::En
            )
            .as_deref(),
            Some("2k in · 800 out")
        );
        assert_eq!(
            usage_line(&usage(None, None, None, Some(1_500)), Lang::En).as_deref(),
            Some("1.5k tokens")
        );
        assert_eq!(usage_line(&usage(None, None, None, None), Lang::En), None);
    }

    #[test]
    fn pending_turn_pulses_until_first_delta_or_failure() {
        let mut surface = ChatSurface::new();
        let (reader, commands, _updates) = Reader::test_pair();
        surface.reader = Some(reader);
        surface.transcript = Some(transcript());
        surface.validated_ready = true;
        surface.lang = Lang::En;
        send_question(&mut surface);
        assert!(matches!(
            commands.recv_timeout(Duration::from_millis(50)).unwrap(),
            Command::Send(_)
        ));
        assert!(surface.animating());
        let width = surface.conversation_rect().w;
        surface.rebuild_messages(width);
        let pending = surface.message_layouts.last().unwrap();
        assert_eq!(
            message_content_height(pending),
            role::ui().metrics.line_height
        );

        let attempt_id = koru_ai_core::InferenceAttemptId::new();
        surface.apply_update(event(PublicAiEvent::TextDelta {
            attempt_id,
            text: "A".into(),
            at: Timestamp::from_millis(2),
        }));
        assert!(!surface.animating());

        let mut failed = ChatSurface::new();
        let (reader, commands, _updates) = Reader::test_pair();
        failed.reader = Some(reader);
        failed.transcript = Some(transcript());
        failed.validated_ready = true;
        send_question(&mut failed);
        assert!(matches!(
            commands.recv_timeout(Duration::from_millis(50)).unwrap(),
            Command::Send(_)
        ));
        assert!(failed.animating());
        failed.apply_update(event(PublicAiEvent::Failed {
            attempt_id,
            error: AiError::new(AiErrorClass::Provider, "failed", true),
            at: Timestamp::from_millis(2),
        }));
        assert!(!failed.animating());
    }

    #[test]
    fn usage_event_labels_the_pending_response() {
        let mut surface = ChatSurface::new();
        surface.lang = Lang::En;
        surface.transcript = Some(transcript());
        surface.pending_user = Some("Question".into());
        surface.draft = "Answer".into();
        let attempt_id = koru_ai_core::InferenceAttemptId::new();
        surface.apply_update(event(PublicAiEvent::Usage {
            attempt_id,
            usage: usage(Some(1_200), Some(340), None, Some(1_540)),
        }));
        let width = surface.conversation_rect().w;
        surface.rebuild_messages(width);

        let pending = surface.message_layouts.last().unwrap();
        assert_eq!(pending.state, MessageState::Pending);
        assert!(pending.usage.is_some());
    }

    #[test]
    fn reported_context_updates_the_ring_without_changing_turn_usage() {
        let mut surface = ChatSurface::new();
        surface.set_viewport(koru_draw::geometry::Rect::new(0.0, 0.0, 900.0, 600.0));
        surface.transcript = Some(transcript());
        let chat = surface.current_chat_id().unwrap();
        let attempt_id = koru_ai_core::InferenceAttemptId::new();
        surface.attempt = Some(attempt_id);

        let inspect_progress = |surface: &mut ChatSurface| -> Option<String> {
            let capture = koru_draw::inspect::Frame::begin(
                1,
                vello::kurbo::Affine::IDENTITY,
                vello::kurbo::Rect::new(0.0, 0.0, 900.0, 600.0),
            );
            let mut scene = vello::Scene::new();
            surface.draw(&mut scene, vello::kurbo::Affine::IDENTITY);
            let snapshot = capture.finish();
            snapshot
                .records
                .iter()
                .find(|record| record.name == "ComposerModel")
                .and_then(|record| {
                    record
                        .properties
                        .iter()
                        .find(|prop| prop.name == "context_progress")
                        .map(|prop| prop.value.clone())
                })
        };
        assert_eq!(inspect_progress(&mut surface), None);

        surface.apply_update(event(PublicAiEvent::ContextUsage {
            attempt_id,
            used: 48_000,
            size: 475_000,
        }));
        assert_eq!(
            surface.context_window_usage.get(&chat),
            Some(&(48_000, 475_000))
        );
        assert!((surface.context_progress().unwrap() - 0.101).abs() < 0.001);
        assert_eq!(inspect_progress(&mut surface).as_deref(), Some("10%"));
        assert_eq!(surface.live_usage, None);

        surface.apply_update(event(PublicAiEvent::ContextUsage {
            attempt_id,
            used: 174_000,
            size: 1_000_000,
        }));
        assert_eq!(inspect_progress(&mut surface).as_deref(), Some("17%"));
    }

    #[test]
    fn reopened_chat_restores_the_latest_reported_context_for_its_model() {
        let mut transcript = transcript();
        let chat = &transcript.chat;
        let message_id = MessageId::new();
        transcript.messages.push(Message {
            id: message_id,
            chat_id: chat.id,
            ordinal: 0,
            role: ChatRole::Assistant,
            state: MessageState::Complete,
            markdown: "Answer".into(),
            origin_message_id: None,
            provider: Some(chat.current_model.provider.clone()),
            requested_model: Some(chat.current_model.requested_model.clone()),
            resolved_model: None,
            error_class: None,
            created_at: Timestamp::from_millis(2),
            completed_at: Some(Timestamp::from_millis(3)),
        });
        transcript.usage.push(MessageUsage {
            message_id,
            usage: AiUsage::default(),
            context: Some(ReportedContextUsage {
                used: 173_700,
                size: 258_400,
            }),
            stop_code: None,
            run_id: None,
        });
        let mut surface = ChatSurface::new();
        surface.transcript = Some(transcript);
        assert_eq!(surface.reported_context_usage(), Some((173_700, 258_400)));
        let snapshot = surface.context_window_snapshot().unwrap();
        assert_eq!(
            (snapshot.used, snapshot.size),
            (Some(173_700), Some(258_400))
        );

        surface.attempt = Some(koru_ai_core::InferenceAttemptId::new());
        assert_eq!(surface.reported_context_usage(), None);
        surface.attempt = None;
        surface
            .transcript
            .as_mut()
            .unwrap()
            .chat
            .current_model
            .requested_model = "another-model".into();
        assert_eq!(surface.reported_context_usage(), None);
    }

    #[test]
    fn transcript_usage_labels_historical_messages_and_grows_geometry() {
        let mut surface = ChatSurface::new();
        surface.lang = Lang::En;
        let mut transcript = transcript();
        let message_id = MessageId::new();
        transcript.messages.push(Message {
            id: message_id,
            chat_id: transcript.chat.id,
            ordinal: 0,
            role: ChatRole::Assistant,
            state: MessageState::Complete,
            markdown: "Answer".into(),
            origin_message_id: None,
            provider: None,
            requested_model: None,
            resolved_model: None,
            error_class: None,
            created_at: Timestamp::from_millis(1),
            completed_at: Some(Timestamp::from_millis(2)),
        });
        surface.transcript = Some(transcript);
        let width = surface.conversation_rect().w;
        surface.rebuild_messages(width);
        let without_usage = message_height(&surface.message_layouts[0]);
        assert!(surface.message_layouts[0].usage.is_none());

        surface
            .transcript
            .as_mut()
            .unwrap()
            .usage
            .push(MessageUsage {
                message_id,
                usage: usage(Some(2_000), Some(800), None, Some(2_800)),
                context: None,
                stop_code: None,
                run_id: None,
            });
        surface.rebuild_messages(width);
        let message = &surface.message_layouts[0];
        assert!(message.usage.is_some());
        assert_eq!(
            message_height(message) - without_usage,
            role::hint().metrics.line_height + USAGE_GAP
        );
    }
}
