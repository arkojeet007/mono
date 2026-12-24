// SPDX-License-Identifier: MPL-2.0

//! The composer's voice input (D103), driven as a host drives it: the
//! microphone asks, the host's controller is played by hand through the
//! composer's own `DictationTarget` and [`ChatSurface::show_dictation`], and
//! no microphone, model or worker is anywhere near.

use std::time::{Duration, Instant};

use koru_ai_core::InferenceAttemptId;
use koru_ui::dictation::DictationTarget;
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::*;

fn transcript() -> koru_ai_wire::ChatTranscript {
    let now = koru_ai_core::Timestamp::from_millis(1);
    let chat_id = koru_ai_core::ChatId::new();
    koru_ai_wire::ChatTranscript {
        active_attempt: None,
        sources: Vec::new(),
        chat: koru_ai_core::Chat {
            id: chat_id,
            title: "Test chat".into(),
            private: false,
            current_model: koru_ai_core::ModelSelection {
                provider: koru_ai_core::AiProviderId::parse(koru_ai_core::AiProviderId::OPENAI)
                    .unwrap(),
                requested_model: "gpt-test".into(),
                default_reasoning: koru_ai_core::ReasoningChoice::Default,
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

fn surface() -> ChatSurface {
    let mut surface = ChatSurface::new();
    surface.validated_ready = true;
    surface.transcript = Some(transcript());
    surface.offer_dictation(true);
    surface.composer_rect();
    surface
}

fn listening(level: u8) -> Option<DictationShown> {
    Some(DictationShown {
        level,
        listening: true,
        finishing: false,
        realtime: true,
    })
}

fn listening_compact(level: u8) -> Option<DictationShown> {
    Some(DictationShown {
        level,
        listening: true,
        finishing: false,
        realtime: false,
    })
}

fn centre(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5)
}

fn node(surface: &ChatSurface, key: ElKey) -> Rect {
    let (_, frame) = surface
        .dictation_frame(Instant::now())
        .expect("the row is shown");
    frame.node(key).expect("the button is in the row").rect
}

#[test]
fn a_model_is_required_for_dictation_and_send_even_with_a_draft() {
    use crate::composer_shell::{MICROPHONE, SEND};

    let mut chat = ChatSurface::new();
    chat.lang = koru_i18n::Lang::En;
    chat.offer_dictation(true);
    chat.offer_microphone_choice(true);
    chat.composer.set_text("Keep this draft");
    chat.composer_rect();
    assert!(chat.tool_mode_button().is_none());
    let shell = chat.composer_shell.as_ref().unwrap();
    for key in [MICROPHONE, SEND] {
        assert!(shell.frame.node(key).unwrap().disabled);
    }

    let (x, y) = centre(chat.mic_button().unwrap());
    chat.mouse_move(x, y);
    assert_eq!(chat.dictation.tooltip.label(), Some("Select a model first"));
    assert!(chat.dictation.tooltip.shortcut().is_none());
    assert!(chat.composer_dwell.is_none());
    assert!(!chat.composer_context_menu(x, y));
    assert!(!chat.microphone_panel_open());
    assert!(chat.mouse_down(x, y));
    assert!(!chat.take_wants_dictation());

    let (x, y) = centre(chat.send_button());
    chat.mouse_move(x, y);
    assert_eq!(chat.queue_tooltip.label(), Some("Select a model first"));
    assert!(chat.mouse_down(x, y));
    assert_eq!(chat.composer.text(), "Keep this draft");

    chat.transcript = Some(transcript());
    chat.composer_rect();
    assert!(chat.tool_mode_button().is_some());
    let shell = chat.composer_shell.as_ref().unwrap();
    for key in [MICROPHONE, SEND] {
        assert!(!shell.frame.node(key).unwrap().disabled);
    }
    let (x, y) = centre(chat.send_button());
    chat.mouse_move(x, y);
    assert_eq!(chat.queue_tooltip.label(), Some(chat.send_button_name()));
    let (x, y) = centre(chat.mic_button().unwrap());
    chat.mouse_move(x, y);
    assert_eq!(chat.dictation.tooltip.label(), Some("Dictate"));
    assert!(chat.mouse_down(x, y));
    assert!(chat.take_wants_dictation());
}

/// **The microphone sits just before send**, the send button's size, and a
/// press on it asks the host — once — with the keyboard in the composer.
#[test]
fn the_microphone_is_in_the_footer_just_before_send() {
    let mut bare = ChatSurface::new();
    bare.composer_rect();
    assert!(bare.mic_button().is_none(), "no microphone unless offered");

    let mut surface = surface();
    let send = surface.send_button();
    let mic = surface.mic_button().expect("offered, so shown");
    assert_eq!((mic.w, mic.h, mic.y), (send.w, send.h, send.y));
    assert!(mic.x + mic.w < send.x, "left of send: {mic:?} {send:?}");
    assert!(
        surface.composer_toolbar_rect().x + surface.composer_toolbar_rect().w <= mic.x,
        "the toolbar's controls give way to it"
    );
    assert!(surface.composer.is_blank(), "shown with no text as well");

    let (x, y) = centre(mic);
    assert!(surface.mouse_down(x, y));
    assert!(surface.take_wants_dictation(), "the host is asked");
    assert!(!surface.take_wants_dictation(), "once");
    assert_eq!(surface.focus, Focus::Composer);
}

/// **Recording replaces the idle microphone with the compact inline pill**
/// (`■ 0:07 ·▂█▅·`) beside Send, hiding the Agent chip while keeping `+` and
/// Send in place. The session's end restores the idle composer.
#[test]
fn recording_shows_inline_pill_beside_send() {
    let mut surface = surface();
    let now = Instant::now();
    assert!(surface.show_dictation(listening(4), now));
    assert!(surface.dictating());
    surface.composer_rect();

    let send = surface.send_button();
    let (_, frame) = surface.dictation_frame(now).expect("the pill is shown");
    let stop = frame.node(STOP).expect("■ pill").rect;
    assert!(
        stop.x + stop.w < send.x,
        "inline pill sits directly left of send: {stop:?} {send:?}"
    );
    assert!(
        (stop.y - send.y).abs() < 0.5 && (stop.h - send.h).abs() < 0.5,
        "inline pill aligns vertically with send: {stop:?} {send:?}"
    );
    assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);

    let mut scene = Scene::new();
    surface.draw(&mut scene, Affine::IDENTITY);
    assert!(
        surface.show_dictation(None, now),
        "the session's end is a frame"
    );
    assert!(!surface.dictating());
    assert!(
        surface.dictation_frame(now).is_none(),
        "and the pill is gone"
    );
}

/// The timer reads minutes and seconds, from the moment the microphone
/// opened, and holds still once the recording is stopped.
#[test]
fn the_timer_counts_from_the_open_microphone_and_holds_at_the_stop() {
    assert_eq!(clock_text(Duration::from_secs(7)), "0:07");
    assert_eq!(clock_text(Duration::from_secs(83)), "1:23");
    assert_eq!(clock_text(Duration::from_secs(725)), "12:05");

    let start = Instant::now();
    let mut recording = Recording::new(
        DictationShown {
            listening: false,
            ..DictationShown::default()
        },
        start,
    );
    assert_eq!(
        recording.clock(start + Duration::from_secs(3)),
        Duration::ZERO
    );
    let open = start + Duration::from_secs(2);
    recording.update(listening(1).unwrap(), open);
    assert_eq!(
        recording.clock(open + Duration::from_secs(7)),
        Duration::from_secs(7)
    );
    let stop = open + Duration::from_secs(9);
    recording.update(
        DictationShown {
            finishing: true,
            ..listening(0).unwrap()
        },
        stop,
    );
    assert_eq!(
        recording.clock(stop + Duration::from_secs(30)),
        Duration::from_secs(9)
    );
}

/// **Partial words stream in provisional, then settle.** The composition is
/// the editor's own: open, it is drawn dim and underlined and is not the
/// message; committed, it is ordinary text after what was typed.
#[test]
fn partial_then_final_text_lands_at_the_caret() {
    let mut surface = surface();
    surface.composer.set_text("Hello ");
    let composer = surface.dictation_composer();
    assert!(composer.begin_composition(()));
    composer.update_composition((), "wor");
    composer.update_composition((), "world, how");
    assert!(composer.composing(), "drawn as provisional words");
    assert_eq!(composer.text(), "Hello ", "not the message yet");

    composer.commit_composition((), "world, how are you");
    assert!(!composer.composing(), "settled");
    assert_eq!(composer.text(), "Hello world, how are you");
}

/// **✕ throws away only what this recording put in**: the text typed before
/// it stays, byte for byte.
#[test]
fn cancel_removes_only_the_dictated_words() {
    let mut surface = surface();
    surface.composer.set_text("Typed first. ");
    let composer = surface.dictation_composer();
    assert!(composer.begin_composition(()));
    composer.update_composition((), "and then some spoken words");
    composer.cancel_composition(());
    assert!(!composer.composing());
    assert_eq!(composer.text(), "Typed first. ");
}

/// **What a press means while recording**: clicking the pill or text stops and
/// keeps; clicking an enabled Send stops-and-sends; clicking *Switch to High
/// accuracy* in Compact mode upgrades; a press outside the composer is ordinary.
#[test]
fn a_press_while_recording_stops_sends_or_switches_tier() {
    let mut surface = surface();
    surface.set_viewport(Rect::new(0.0, 0.0, 900.0, 700.0));
    assert_eq!(
        surface.dictation_press_at(10.0, 10.0),
        None,
        "nothing is recording"
    );
    surface.show_dictation(listening(3), Instant::now());
    surface.composer_rect();

    let (x, y) = centre(node(&surface, STOP));
    assert_eq!(surface.dictation_press_at(x, y), Some(DictationPress::Stop));
    let (x, y) = centre(surface.composer_text_rect());
    assert_eq!(
        surface.dictation_press_at(x, y),
        Some(DictationPress::Stop),
        "a press in the text is spent on the stop"
    );
    // While empty, Send is disabled (dimmed) and does not arm StopAndSend.
    let (sx, sy) = centre(surface.send_button());
    assert_eq!(
        surface.dictation_press_at(sx, sy),
        Some(DictationPress::Stop)
    );
    // Once spoken words stream in, Send becomes active and stops-and-sends.
    {
        let composer = surface.dictation_composer();
        assert!(composer.begin_composition(()));
        composer.update_composition((), "Can you hear me now?");
    }
    assert_eq!(
        surface.dictation_press_at(sx, sy),
        Some(DictationPress::StopAndSend)
    );
    let composer = surface.composer_hit_rect;
    assert_eq!(
        surface.dictation_press_at(composer.x + 4.0, composer.y - 40.0),
        None,
        "above the composer is the conversation's"
    );
    // A press that did reach the surface on the composer is spent there.
    assert_eq!(surface.dictation_mouse_down(x, y), Some(true));

    // Compact mode draws the clickable *Switch to High accuracy* link.
    surface.dictation_composer().cancel_composition(());
    surface.show_dictation(listening_compact(3), Instant::now());
    let mut scene = Scene::new();
    surface.draw(&mut scene, Affine::IDENTITY);
    let link = surface
        .dictation_switch_link_for_host_test()
        .expect("Compact mode exposes Switch to High accuracy link");
    let (lx, ly) = centre(link);
    assert_eq!(
        surface.dictation_press_at(lx, ly),
        Some(DictationPress::SwitchToHighAccuracy)
    );
}

/// **Escape while recording never arms the stop of a running reply** — the
/// host stops the recording with it — and once nothing records, Escape
/// arms it as before.
#[test]
fn escape_while_dictating_does_not_arm_the_reply_stop() {
    let mut surface = surface();
    surface.attempt = Some(InferenceAttemptId::new());
    surface.show_dictation(listening(2), Instant::now());
    let escape = Key::Named(NamedKey::Escape);

    assert!(surface.key(&escape, None, ModifiersState::empty()));
    assert!(surface.stop_armed_at.is_none(), "nothing is armed");
    assert!(
        !surface.key(&Key::Named(NamedKey::Shift), None, ModifiersState::SHIFT),
        "a modifier alone is not a key that stops"
    );

    surface.show_dictation(None, Instant::now());
    assert!(surface.key(&escape, None, ModifiersState::empty()));
    assert!(
        surface.stop_armed_at.is_some(),
        "not dictating: Escape arms"
    );
}

/// **Frames only while the microphone is open.** Nothing is due while
/// idle, while a model loads, once the recording is stopped, or after it
/// ends; while it listens, a frame is due every `FRAME` and each one moves
/// the waveform on — and none of it is `animating`, the host's fast wake.
#[test]
fn the_waveform_asks_for_frames_only_while_recording() {
    let mut surface = surface();
    let start = Instant::now();
    assert!(surface.dictation_deadline().is_none(), "idle");

    surface.show_dictation(
        Some(DictationShown {
            listening: false,
            ..DictationShown::default()
        }),
        start,
    );
    assert!(
        surface.dictation_deadline().is_none(),
        "the model is loading: nothing moves"
    );

    surface.show_dictation(listening(6), start);
    let due = surface
        .dictation_deadline()
        .expect("listening: a frame is due");
    assert!(due <= start + FRAME);
    assert!(!surface.animating(), "a deadline, never the 8 ms wake");
    assert!(!surface.maintain_dictation(start), "not before it is due");
    let later = start + BAR_EVERY * 3;
    assert!(surface.maintain_dictation(later), "a frame");
    let bars = surface.dictation.live.as_ref().unwrap().levels.clone();
    assert_eq!(bars, [6, 6, 6], "a bar a sample, at the level heard");
    assert!(!surface.maintain_dictation(later), "once per deadline");

    surface.show_dictation(
        Some(DictationShown {
            finishing: true,
            ..listening(0).unwrap()
        }),
        later,
    );
    assert!(
        surface.dictation_deadline().is_none(),
        "finishing: the line holds still"
    );
    surface.show_dictation(None, later);
    assert!(surface.dictation_deadline().is_none(), "ended");
    assert!(!surface.maintain_dictation(later + FRAME * 10));
}

/// A stall does not make the waveform loop through every sample it missed.
#[test]
fn a_stall_catches_up_a_few_bars_and_starts_again() {
    let start = Instant::now();
    let mut recording = Recording::new(listening(2).unwrap(), start);
    recording.sample(start + Duration::from_secs(60));
    assert_eq!(recording.levels.len(), CATCH_UP as usize);
    assert!(recording.phase(start + Duration::from_secs(60)) < 0.01);
}

/// **The inline pill is disabled while transcribing** (`◌ Transcribing…`) and
/// Send stays disabled until the final transcript commits.
#[test]
fn stop_and_send_are_disabled_while_finishing() {
    let mut surface = surface();
    let now = Instant::now();
    surface.show_dictation(listening(5), now);
    {
        let composer = surface.dictation_composer();
        assert!(composer.begin_composition(()));
        composer.update_composition((), "Some spoken words");
    }
    assert!(
        surface.dictation_send_enabled(),
        "send enabled once words stream in"
    );
    surface.show_dictation(
        Some(DictationShown {
            finishing: true,
            ..listening(0).unwrap()
        }),
        now,
    );
    surface.composer_rect();
    let (_, frame) = surface.dictation_frame(now).unwrap();
    assert!(frame.node(STOP).unwrap().state.disabled, "pill is spent");
    assert!(
        !surface.dictation_send_enabled(),
        "send disabled while transcribing"
    );
}

/// **Inline High accuracy download** replaces the composer status with the
/// progress row and a `Cancel` pill beside dimmed Send.
#[test]
fn inline_download_shows_cancel_pill_and_requests_cancel() {
    let mut surface = surface();
    surface.set_viewport(Rect::new(0.0, 0.0, 900.0, 700.0));
    assert!(surface.set_dictation_download(Some(DictationDownload {
        fraction: Some(0.42),
    })));
    assert!(surface.dictation_downloading());
    assert!(!surface.dictation_send_enabled());

    let mut scene = Scene::new();
    surface.draw(&mut scene, Affine::IDENTITY);
    let (_, frame) = surface
        .dictation_frame(Instant::now())
        .expect("cancel pill is shown");
    let cancel = frame.node(DOWNLOAD_CANCEL).expect("Cancel pill").rect;
    assert!(frame.diagnostics.is_empty(), "{:?}", frame.diagnostics);

    let (x, y) = centre(cancel);
    assert!(surface.mouse_down(x, y));
    assert!(surface.take_wants_cancel_voice_download());
    assert!(!surface.take_wants_cancel_voice_download(), "once");

    assert!(surface.set_dictation_download(None));
    assert!(!surface.dictation_downloading());
}

/// All dictation strings are translated in every language the app speaks, and
/// the microphone's tooltip teaches the shortcut documents use.
#[test]
fn the_controls_say_what_they_do() {
    for lang in koru_i18n::Lang::ALL {
        for key in [
            koru_i18n::Key::AiDictate,
            koru_i18n::Key::AiDictationCancel,
            koru_i18n::Key::AiDictationStop,
            koru_i18n::Key::AiDictationListening,
            koru_i18n::Key::AiDictationAddingWords,
            koru_i18n::Key::AiDictationTranscribing,
            koru_i18n::Key::AiDictationBatchBefore,
            koru_i18n::Key::AiDictationBatchAppendBefore,
            koru_i18n::Key::AiDictationSwitchHighAccuracy,
            koru_i18n::Key::AiDictationBatchAfter,
            koru_i18n::Key::AiDictationBatchAppendAfter,
            koru_i18n::Key::AiDictationDownloadingHighAccuracy,
            koru_i18n::Key::AiDictationCancelDownload,
        ] {
            assert!(!koru_i18n::t(lang, key).is_empty(), "{lang:?} {key:?}");
        }
    }
    let mut surface = surface();
    let mic = surface.mic_button().unwrap();
    let (x, y) = centre(mic);
    assert!(surface.dictation_hover((0.0, 0.0), x, y));
    assert_eq!(
        surface.dictation.tooltip.label(),
        Some(koru_i18n::t(surface.lang, koru_i18n::Key::AiDictate))
    );
    if koru_keys::hint::shown(koru_keys::Section::Tooltip) {
        assert_eq!(
            surface.dictation.tooltip.shortcut(),
            Some(koru_keys::label_of(koru_keys::ShortcutId::Dictate).as_str())
        );
    }

    surface.show_dictation(listening(1), Instant::now());
    surface.composer_rect();
    let (x, y) = centre(node(&surface, STOP));
    surface.dictation_hover((0.0, 0.0), x, y);
    assert_eq!(
        surface.dictation.tooltip.label(),
        Some(koru_i18n::t(surface.lang, koru_i18n::Key::AiDictationStop))
    );
}
