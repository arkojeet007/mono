// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_ai_core::bots::{BotChatLabel, BotChatPurpose, BotConversation, BotId};
use koru_ai_core::{AiProviderId, Chat, ModelSelection, ReasoningChoice};

#[test]
fn native_notice_is_bounded_exact_turn_scoped_and_not_reply_prose() {
    let mut state = State::new(&mut opened(), Instant::now());
    let boot = Uuid::new_v4();
    let make = |state: &State, cursor| {
        let mut entry = event(state, cursor, None);
        entry.observation.event = wire::AgentEvent::Notice {
            turn_id: entry.observation.turn.id.to_string().parse().unwrap(),
            text: "n".repeat(3000),
        };
        entry
    };
    let mut stale = make(&state, 1);
    stale.observation.turn.session = Uuid::new_v4();
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 1,
        gap: false,
        entries: vec![stale],
    });
    assert!(state.notice.is_none());
    let exact = make(&state, 2);
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 2,
        gap: false,
        entries: vec![exact.clone()],
    });
    assert_eq!(state.notice.take().unwrap().len(), 2048);
    assert!(state.live.values().all(|live| live.text.is_empty()));
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 2,
        gap: false,
        entries: vec![exact],
    });
    assert!(
        state.notice.is_none(),
        "observed cursors never repeat the diagnostic"
    );
}

#[test]
fn saved_attachment_tiles_keep_the_accepted_message_and_order_on_refresh() {
    let mut state = State::new(&mut opened(), Instant::now());
    let mut saved = message(1, Uuid::new_v4());
    saved.sender = "person:synthetic".into();
    let attachment = koru_ai_core::ChatAttachment {
        id: koru_ai_core::ChatAttachmentId::new(),
        message_id: Some(MessageId::from_uuid(saved.id)),
        ordinal: Some(0),
        kind: koru_ai_core::AttachmentKind::File,
        source: koru_ai_core::AttachmentSource::Drop,
        file_name: "fixture.txt".into(),
        media_type: "text/plain".into(),
        byte_count: 5,
        dimensions: None,
        origin: None,
        reference_path: None,
        created_at: Timestamp::from_millis(7),
    };
    saved
        .content
        .attachments
        .push(serde_json::to_value(&attachment).unwrap());
    assert!(state.ingest(saved.clone()));
    assert_eq!(state.transcript().attachments, vec![attachment.clone()]);
    assert!(!state.ingest(saved));
    state.ingest(message(2, Uuid::new_v4()));
    assert_eq!(state.transcript().attachments, vec![attachment]);
}

pub(crate) fn opened() -> Opened {
    let bot = BotId::from_uuid(Uuid::new_v4());
    let now = Timestamp::from_millis(7);
    Opened {
        navigation: Default::default(),
        snapshot: wire::Snapshot {
            send_workspace: None,
            room: None,
            joined: true,
            participants: vec![],
            origin: None,
            context_usage: None,
            conversation: BotConversation {
                activity: None,
                chat: Chat {
                    id: ChatId::new(),
                    title: "Main".into(),
                    private: false,
                    current_model: ModelSelection {
                        provider: AiProviderId::parse("agent-codex").unwrap(),
                        requested_model: "qualified-model".into(),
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
                label: BotChatLabel {
                    bot_id: bot,
                    bot_name: "Test Bot".into(),
                    purpose: BotChatPurpose::Main,
                },
            },
            revision: 7,
            settings_revision: 1,
            paused: false,
            team_paused: false,
            waiting_messages: 0,
            head_sequence: 0,
            turns: vec![wire::ActiveTurn {
                id: Uuid::new_v4(),
                bot: bot.as_uuid(),
                state: "running".into(),
                generation: 2,
                worker: Some(Uuid::new_v4()),
                session: Some(Uuid::new_v4()),
                reply_message: Some(Uuid::new_v4()),
                created_at_ms: 8,
                details: serde_json::json!({}),
            }],
        },
        messages: vec![],
        before: None,
        after: 0,
        settings: None,
        questions: vec![],
        attention: Default::default(),
    }
}

pub(crate) fn event(state: &State, cursor: u64, text: Option<&str>) -> wire::Event {
    let turn = state.primary_turn().unwrap();
    let turn_id = turn.id.to_string().parse().unwrap();
    wire::Event {
        cursor,
        observation: wire::Observation {
            thread: state.thread().as_uuid(),
            bot: state.snapshot.conversation.label.bot_id.as_uuid(),
            turn,
            event: match text {
                None => wire::AgentEvent::TurnStarted { turn_id },
                Some(text) => wire::AgentEvent::MessageDelta {
                    turn_id,
                    text: text.into(),
                },
            },
        },
    }
}

pub(crate) fn message(sequence: u64, id: Uuid) -> wire::Message {
    wire::Message {
        workspace: None,
        sender_info: None,
        published_reply: false,
        id,
        sequence,
        sender: Uuid::new_v4().to_string(),
        kind: "words".into(),
        content: wire::Content {
            body: "Saved reply".into(),
            attachments: vec![],
            references: vec![],
            in_reply_to: None,
            deadline_ms: None,
            reply_to: "none".into(),
        },
        created_at_ms: 18,
    }
}

#[test]
fn live_gap_never_displays_a_suffix_as_the_whole_answer() {
    let mut state = State::new(&mut opened(), Instant::now());
    let boot = Uuid::new_v4();
    let events = vec![event(&state, 1, None), event(&state, 2, Some("start "))];
    assert!(state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 2,
        gap: false,
        entries: events
    }));
    assert_eq!(state.live.values().next().unwrap().text, "start ");
    let events = vec![event(&state, 4, Some("suffix"))];
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 4,
        gap: true,
        entries: events,
    });
    assert!(state.gap);
    assert!(state.live.values().all(|live| live.text.is_empty()));
    let events = vec![event(&state, 5, Some("more suffix"))];
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 5,
        gap: false,
        entries: events,
    });
    assert!(state.live.values().all(|live| live.text.is_empty()));
}

#[test]
fn repeated_events_and_foreign_turns_cannot_duplicate_or_pollute_live_reply() {
    let mut state = State::new(&mut opened(), Instant::now());
    let boot = Uuid::new_v4();
    let events = vec![event(&state, 1, None), event(&state, 2, Some("hello"))];
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 2,
        gap: false,
        entries: events.clone(),
    });
    assert!(!state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 2,
        gap: false,
        entries: events
    }));
    let mut stale = event(&state, 3, Some("wrong session"));
    stale.observation.turn.session = Uuid::new_v4();
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 3,
        gap: false,
        entries: vec![stale],
    });
    assert_eq!(state.live.values().next().unwrap().text, "hello");
    assert_eq!(
        state.live.values().next().unwrap().progress,
        crate::bot_presentation::Progress::Typing
    );
}

#[test]
fn native_activity_stops_typing_at_tools_and_forgets_it_after_a_feed_gap() {
    use crate::bot_presentation::Progress;
    let mut state = State::new(&mut opened(), Instant::now());
    let boot = Uuid::new_v4();
    let entries = vec![event(&state, 1, None), event(&state, 2, Some("hello"))];
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 2,
        gap: false,
        entries,
    });
    assert_eq!(
        state.live.values().next().unwrap().progress,
        Progress::Typing
    );
    let mut tool = event(&state, 3, None);
    tool.observation.event = wire::AgentEvent::ToolStarted {
        turn_id: tool.observation.turn.id.to_string().parse().unwrap(),
        tool_call_id: Uuid::new_v4().to_string().parse().unwrap(),
        label: "WebFetch".into(),
        input: None,
        parent: None,
    };
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 3,
        gap: false,
        entries: vec![tool],
    });
    assert_eq!(
        state.live.values().next().unwrap().progress,
        Progress::Thinking
    );
    let entries = vec![event(&state, 4, Some("answer"))];
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 4,
        gap: false,
        entries,
    });
    assert_eq!(
        state.live.values().next().unwrap().progress,
        Progress::Typing
    );
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 5,
        gap: true,
        entries: vec![],
    });
    assert_eq!(
        state.live.values().next().unwrap().progress,
        Progress::Thinking
    );
}

#[test]
fn publish_replaces_live_identity_and_preserves_real_history_facts() {
    let mut state = State::new(&mut opened(), Instant::now());
    let boot = Uuid::new_v4();
    let events = vec![event(&state, 1, None), event(&state, 2, Some("draft"))];
    state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 2,
        gap: false,
        entries: events,
    });
    let reply = state.live.values().next().unwrap().reply;
    let mut snapshot = state.snapshot.clone();
    snapshot.turns.clear();
    let published = message(4, reply.as_uuid());
    assert!(state.refresh(
        Refreshed {
            navigation: Default::default(),
            snapshot,
            messages: vec![published],
            attention: Default::default(),
            questions: vec![],
            after: 4,
            feed: Feed {
                summary_rev: 0,
                boot,
                cursor: 2,
                gap: false,
                entries: vec![]
            }
        },
        Instant::now()
    ));
    assert!(state.live.is_empty());
    let transcript = state.transcript();
    assert_eq!(transcript.messages.len(), 1);
    let saved = &transcript.messages[0];
    assert_eq!(saved.id, reply);
    assert_eq!(saved.markdown, "Saved reply");
    assert_eq!(saved.created_at.millis(), 18);
    assert!(saved.provider.is_none() && saved.requested_model.is_none());
}

#[test]
fn poll_backpressure_and_old_settings_snapshot_are_safe() {
    let now = Instant::now();
    let mut state = State::new(&mut opened(), now);
    assert!(state.poll(now).is_some());
    assert!(state.poll(now + Duration::from_secs(9)).is_none());
    let snapshot = state.snapshot.clone();
    state.snapshot.settings_revision = 2;
    state.snapshot.conversation.chat.agent_fast = Some(true);
    state.refresh(
        Refreshed {
            navigation: Default::default(),
            snapshot,
            messages: vec![],
            attention: Default::default(),
            questions: vec![],
            after: 0,
            feed: Feed {
                summary_rev: 0,
                boot: Uuid::new_v4(),
                cursor: 0,
                gap: false,
                entries: vec![],
            },
        },
        now,
    );
    assert_eq!(state.snapshot.settings_revision, 2);
    assert_eq!(state.snapshot.conversation.chat.agent_fast, Some(true));
    assert!(state.poll(now).is_none());
    assert!(state.poll(now + REFRESH_INTERVAL).is_some());
}

#[test]
fn room_handoff_projects_recipient_as_an_inline_bot_without_changing_saved_text() {
    let to = Uuid::new_v4();
    let mut room = crate::managed_surface::tests::fixture_room(&[to]);
    room.participants[0].name = "Dos [QA]".into();
    let mut m = message(1, Uuid::new_v4());
    m.content.body = "@dos [QA], tell me a joke about @Tres".into();
    m.content
        .references
        .push(serde_json::json!({"kind":"room_handoff","to":to}));
    let mut initial = opened();
    initial.snapshot.room = Some(room);
    initial.messages = vec![m.clone()];
    let mut state = State::new(&mut initial, Instant::now());
    let transcript = state.transcript();
    assert_eq!(transcript.messages[0].markdown, m.content.body);
    let block = &transcript.blocks[0];
    let drawn = crate::render_chat_block(
        &mut koru_draw::text::TextEngine::new(),
        block.id,
        &block.markdown,
        450.0,
    );
    assert_eq!(
        drawn.text,
        format!(
            "{}Dos [QA], tell me a joke about @Tres",
            crate::doc_links::BOT_CHIP_LEAD
        )
    );
    assert_eq!(drawn.links.len(), 1);
    assert_eq!(drawn.links[0].url, koru_link::bot_link(to, "Dos [QA]"));
    m.content.references.clear();
    assert!(state.ingest(m.clone()));
    assert_eq!(state.transcript().blocks[0].markdown, m.content.body);
}

#[test]
fn saved_markdown_blocks_keep_layout_keys_when_other_history_arrives() {
    let mut state = State::new(&mut opened(), Instant::now());
    let mut first = message(1, Uuid::new_v4());
    first.content.body = "# Heading\n\nA paragraph.\n\n```rust\nlet x = 1;\n```".into();
    assert!(state.ingest(first.clone()));
    let before = state.transcript().blocks;
    assert_eq!(before.len(), 3);
    assert!(!state.ingest(first));
    state.ingest(message(2, Uuid::new_v4()));
    let after = state.transcript().blocks;
    assert_eq!(&before, &after[..3]);
}

#[test]
fn managed_thread_tracks_context_usage_from_snapshot_and_live_events() {
    let mut initial = opened();
    initial.snapshot.context_usage = Some(koru_ai_wire::ReportedContextUsage {
        used: 42_000,
        size: 200_000,
    });
    let mut state = State::new(&mut initial, Instant::now());
    assert_eq!(state.context_usage, Some((42_000, 200_000)));

    let thread = state.thread().as_uuid();
    let bot = state.snapshot.conversation.label.bot_id.as_uuid();
    let turn = wire::Turn {
        id: Uuid::new_v4(),
        generation: 1,
        worker: Uuid::new_v4(),
        session: Uuid::new_v4(),
    };
    let boot = Uuid::new_v4();
    assert!(state.observe(Feed {
        summary_rev: 0,
        boot,
        cursor: 1,
        gap: false,
        entries: vec![wire::Event {
            cursor: 1,
            observation: wire::Observation {
                thread,
                bot,
                turn,
                event: wire::AgentEvent::ContextUsage {
                    used: 68_500,
                    size: 200_000,
                },
            },
        }],
    }));
    assert_eq!(state.context_usage, Some((68_500, 200_000)));

    // A periodic full refresh during the running turn still carries the
    // previous answered turn's snapshot context usage; it must not clobber
    // the newer live reading back and forth.
    let stale_refresh = Refreshed {
        navigation: Default::default(),
        snapshot: state.snapshot.clone(),
        messages: vec![],
        after: 0,
        feed: Feed {
            summary_rev: 0,
            boot,
            cursor: 1,
            gap: false,
            entries: vec![],
        },
        questions: vec![],
        attention: Default::default(),
    };
    state.refresh(stale_refresh, Instant::now());
    assert_eq!(
        state.context_usage,
        Some((68_500, 200_000)),
        "unchanged answered-turn snapshot must not revert live context usage"
    );

    // Once the running turn finishes and persists a new answered-turn
    // context usage, the refresh updates to that new value.
    let mut finished_snapshot = state.snapshot.clone();
    finished_snapshot.context_usage = Some(koru_ai_wire::ReportedContextUsage {
        used: 71_000,
        size: 200_000,
    });
    state.refresh(
        Refreshed {
            navigation: Default::default(),
            snapshot: finished_snapshot,
            messages: vec![],
            after: 0,
            feed: Feed {
                summary_rev: 0,
                boot,
                cursor: 1,
                gap: false,
                entries: vec![],
            },
            questions: vec![],
            attention: Default::default(),
        },
        Instant::now(),
    );
    assert_eq!(state.context_usage, Some((71_000, 200_000)));

    // Switching models clears stale context usage and does not immediately
    // repopulate it from the previous model's answered turn.
    let mut switched_snapshot = state.snapshot.clone();
    switched_snapshot
        .conversation
        .chat
        .current_model
        .requested_model = "claude-opus-4-6[1m]".into();
    state.refresh(
        Refreshed {
            navigation: Default::default(),
            snapshot: switched_snapshot.clone(),
            messages: vec![],
            after: 0,
            feed: Feed {
                summary_rev: 0,
                boot,
                cursor: 1,
                gap: false,
                entries: vec![],
            },
            questions: vec![],
            attention: Default::default(),
        },
        Instant::now(),
    );
    assert_eq!(state.context_usage, None);

    // Subsequent unchanged refreshes keep it cleared until the new model
    // emits live context usage or completes a turn.
    state.refresh(
        Refreshed {
            navigation: Default::default(),
            snapshot: switched_snapshot,
            messages: vec![],
            after: 0,
            feed: Feed {
                summary_rev: 0,
                boot,
                cursor: 1,
                gap: false,
                entries: vec![],
            },
            questions: vec![],
            attention: Default::default(),
        },
        Instant::now(),
    );
    assert_eq!(state.context_usage, None);
}

#[test]
fn running_bot_thread_uses_fast_observe_polls_between_full_refreshes() {
    let now = Instant::now();
    let mut initial = opened();
    let bot = initial.snapshot.conversation.label.bot_id.as_uuid();
    let turn_id = Uuid::new_v4();
    let worker = Uuid::new_v4();
    let session = Uuid::new_v4();
    let reply = Uuid::new_v4();
    initial.snapshot.turns.push(wire::ActiveTurn {
        id: turn_id,
        bot,
        state: "running".into(),
        generation: 1,
        session: Some(session),
        worker: Some(worker),
        reply_message: Some(reply),
        created_at_ms: 10,
        details: serde_json::Value::Null,
    });
    let mut state = State::new(&mut initial, now);

    // Initial poll is full.
    let first = state.poll(now).expect("initial poll");
    assert!(first.full);
    let snapshot = state.snapshot.clone();
    state.refresh(
        Refreshed {
            navigation: Default::default(),
            snapshot,
            messages: vec![],
            attention: Default::default(),
            questions: vec![],
            after: 0,
            feed: Feed {
                summary_rev: 0,
                boot: Uuid::new_v4(),
                cursor: 0,
                gap: false,
                entries: vec![],
            },
        },
        now,
    );

    // While running, the next poll fires after STREAM_POLL_INTERVAL as a
    // lightweight Observe-only tick (`full == false`).
    assert!(state.poll(now + Duration::from_millis(10)).is_none());
    let fast = state
        .poll(now + STREAM_POLL_INTERVAL)
        .expect("fast streaming poll");
    assert!(!fast.full);

    // Settling a fast observe schedules another fast poll until REFRESH_INTERVAL.
    let t1 = now + STREAM_POLL_INTERVAL;
    let boot = state.boot.unwrap();
    let thread = state.thread().as_uuid();
    assert!(state.observe_fast(
        Feed {
            summary_rev: 0,
            boot,
            cursor: 1,
            gap: false,
            entries: vec![
                wire::Event {
                    cursor: 1,
                    observation: wire::Observation {
                        thread,
                        bot,
                        turn: wire::Turn {
                            id: turn_id,
                            generation: 1,
                            worker,
                            session,
                        },
                        event: wire::AgentEvent::TurnStarted {
                            turn_id: turn_id.to_string().parse().unwrap(),
                        },
                    },
                },
                wire::Event {
                    cursor: 2,
                    observation: wire::Observation {
                        thread,
                        bot,
                        turn: wire::Turn {
                            id: turn_id,
                            generation: 1,
                            worker,
                            session,
                        },
                        event: wire::AgentEvent::MessageDelta {
                            turn_id: turn_id.to_string().parse().unwrap(),
                            text: "Hello smoothly".into(),
                        },
                    },
                },
            ],
        },
        t1,
    ));
    assert_eq!(state.live[&turn_id].text, "Hello smoothly");

    // Once REFRESH_INTERVAL elapses, the next poll automatically upgrades back
    // to a full snapshot/history refresh.
    let full_again = state
        .poll(now + REFRESH_INTERVAL)
        .expect("periodic full refresh");
    assert!(full_again.full);
}

#[test]
fn the_initial_card_scan_continues_immediately_and_settles_even_if_empty() {
    let now = Instant::now();
    let mut initial = opened();
    initial.snapshot.turns.clear();
    let first = Some(Uuid::new_v4());
    let second = Some(Uuid::new_v4());
    initial.navigation.next = first;
    let mut state = State::new(&mut initial, now);
    let boot = Uuid::new_v4();
    for (after, next) in [(first, second), (second, None)] {
        let poll = state.poll(now).expect("continue without idle backoff");
        assert!(poll.full);
        assert_eq!(poll.navigation_after, after);
        assert!(state.poll(now).is_none());
        let changed = state.refresh(
            Refreshed {
                navigation: crate::managed_navigation::Page {
                    after,
                    next,
                    ..Default::default()
                },
                snapshot: state.snapshot.clone(),
                messages: vec![],
                attention: Default::default(),
                questions: vec![],
                after: 0,
                feed: Feed {
                    summary_rev: 0,
                    boot,
                    cursor: 0,
                    gap: false,
                    entries: vec![],
                },
            },
            now,
        );
        if next.is_none() {
            assert!(changed);
        }
    }
    assert!(!state.navigation.opening);
    assert!(state.poll(now).is_none());
}

#[test]
fn idle_polling_backs_off_to_two_seconds_and_resets_on_activity() {
    let mut now = Instant::now();
    let mut initial = opened();
    initial.snapshot.turns.clear();
    let boot = Uuid::new_v4();
    let mut state = State::new(&mut initial, now);

    let empty_refresh = |snapshot: wire::Snapshot| Refreshed {
        navigation: Default::default(),
        snapshot,
        messages: vec![],
        attention: Default::default(),
        questions: vec![],
        after: 0,
        feed: Feed {
            summary_rev: 0,
            boot,
            cursor: 0,
            gap: false,
            entries: vec![],
        },
    };

    // First unchanged idle refresh: still at 500 ms (REFRESH_INTERVAL).
    assert!(state.poll(now).is_some());
    let snap = state.snapshot.clone();
    state.refresh(empty_refresh(snap.clone()), now);
    assert!(state.poll(now + Duration::from_millis(499)).is_none());
    now += REFRESH_INTERVAL;
    assert!(state.poll(now).is_some());

    // Second unchanged idle refresh: steps to 1 s.
    state.refresh(empty_refresh(snap.clone()), now);
    assert!(state.poll(now + REFRESH_INTERVAL).is_none());
    now += Duration::from_secs(1);
    assert!(state.poll(now).is_some());

    // Third unchanged idle refresh: steps to IDLE_REFRESH_MAX (2 s).
    state.refresh(empty_refresh(snap.clone()), now);
    assert!(state.poll(now + Duration::from_secs(1)).is_none());
    now += IDLE_REFRESH_MAX;
    assert!(state.poll(now).is_some());

    // Requesting a refresh immediately resets backoff and polls now.
    state.refresh(empty_refresh(snap.clone()), now);
    state.request_full_refresh(now);
    assert!(state.poll(now).is_some());
    state.refresh(empty_refresh(snap), now);
    assert!(state.poll(now + REFRESH_INTERVAL).is_some());
}

#[test]
fn background_running_bot_tab_polls_slowly_and_stops_once_settled() {
    let mut now = Instant::now();
    let mut initial = opened();
    let bot = initial.snapshot.conversation.label.bot_id.as_uuid();
    initial.snapshot.turns.push(wire::ActiveTurn {
        id: Uuid::new_v4(),
        bot,
        state: "running".into(),
        generation: 1,
        session: None,
        worker: None,
        reply_message: None,
        created_at_ms: 10,
        details: serde_json::Value::Null,
    });
    let mut state = State::new(&mut initial, now);

    // First background pass schedules a future 2 s check instead of polling immediately.
    assert!(state.poll_background(now).is_none());
    assert_eq!(
        state.background_deadline(),
        Some(now + BACKGROUND_POLL_INTERVAL)
    );

    // Before the 2 s deadline expires, nothing polls.
    assert!(
        state
            .poll_background(now + Duration::from_secs(1))
            .is_none()
    );

    // At 2 s, a full refresh fires to check whether the turn finished.
    now += BACKGROUND_POLL_INTERVAL;
    let poll = state
        .poll_background(now)
        .expect("background full refresh poll");
    assert!(poll.full);

    // Once the refresh reports no running turns, background polling stops completely.
    let mut finished = state.snapshot.clone();
    finished.turns.clear();
    state.refresh(
        Refreshed {
            navigation: Default::default(),
            snapshot: finished,
            messages: vec![],
            attention: Default::default(),
            questions: vec![],
            after: 0,
            feed: Feed {
                summary_rev: 0,
                boot: Uuid::new_v4(),
                cursor: 0,
                gap: false,
                entries: vec![],
            },
        },
        now,
    );
    assert_eq!(state.background_deadline(), None);
    assert!(
        state
            .poll_background(now + BACKGROUND_POLL_INTERVAL)
            .is_none()
    );
}
