// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::managed_surface::tests::surface;

mod assignment;

#[test]
fn main_pill_freezes_clear_boundary_and_opens_the_named_routine_in_chat() {
    let (mut v, commands, _) = surface();
    let id = Uuid::new_v4();
    let mut pill = QueuePill {
        count: 6,
        results: 2,
        through: Some(9),
        more: false,
        routines: vec![wire::RoutineShare {
            routine: id,
            name: "Growth".into(),
            revision: 1,
            enabled: true,
            results: 2,
            questions: 0,
            newest_ms: 16,
            next_due_ms: None,
        }],
    };
    v.review.pending = None;
    assert!(v.set_queue_pill(Some(pill.clone())));
    v.refresh_reviews();
    assert!(v.review.pending.is_none());
    assert_eq!(v.review_label().as_deref(), Some("6"));
    assert!(v.review_pill_context_menu());
    pill.through = Some(10);
    pill.results += 1;
    pill.count += 1;
    v.set_queue_pill(Some(pill.clone()));
    assert!(v.review_action(Part::ClearAll));
    assert!(matches!(
        v.take_queue_request(),
        Some(QueueRequest::Clear {
            count: 2,
            through: 9
        })
    ));
    assert!(v.review_pill_context_menu());
    assert!(v.review_action(Part::Show(1)));
    assert!(v.take_queue_request().is_none());
    assert!(v.review.open && !v.review.menu);
    assert!(matches!(
        commands.try_recv().unwrap(),
        Command::RoutineReview { command: wire::Command::Reviews {routine:Some(r), ..}, ..} if r==id
    ));
    v.set_queue_pill(Some(QueuePill::default()));
    assert!(v.review_label().is_none());
    assert!(!v.review_pill_context_menu());
}

#[test]
fn main_pill_opens_the_original_card_on_the_composer_for_one_or_many_results() {
    for count in [1, 6] {
        let (mut v, commands, _) = surface();
        let (bot, thread, _) = v.review_subject().unwrap();
        v.review.pending = None;
        v.set_queue_pill(Some(QueuePill {
            count,
            results: count,
            ..Default::default()
        }));
        assert!(v.pill_request());
        assert!(v.take_queue_request().is_none());
        assert!(v.review.open && v.focus == Focus::Composer);
        let Command::RoutineReview {
            request,
            command: wire::Command::Reviews { routine: None, .. },
            ..
        } = commands.try_recv().unwrap()
        else {
            panic!()
        };
        let result = item();
        assert!(v.review_response(
            thread,
            request,
            Ok(wire::Response::Reviews {
                page: wire::ReviewPage {
                    bot: bot.as_uuid(),
                    count,
                    items: vec![result.clone()],
                    next: None,
                    routines: vec![]
                }
            })
        ));
        let Command::RoutineReview {
            request,
            command: wire::Command::Review { occurrence, .. },
            ..
        } = commands.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(occurrence, result.occurrence);
        assert!(v.review_response(
            thread,
            request,
            Ok(wire::Response::Review {
                detail: wire::ReviewDetail {
                    bot: bot.as_uuid(),
                    item: result,
                    text: "Result".into(),
                    offset: 0,
                    next: None,
                    run: None,
                    replied: None
                }
            })
        ));
        assert_eq!(
            v.attached_review().unwrap().detail.item.occurrence,
            occurrence
        );
        assert!(v.pill_request());
        assert!(!v.review.open);
    }
}

fn item() -> wire::ReviewItem {
    wire::ReviewItem {
        occurrence: Uuid::new_v4(),
        routine: Uuid::new_v4(),
        name: "Pricing".into(),
        card: Uuid::new_v4(),
        reply: Uuid::new_v4(),
        published_at_ms: 1,
        review: Some("pending".into()),
        preview: "A price changed".into(),
        truncated: false,
        revision: 3,
        shown_card: None,
        question: None,
        failed_start: None,
        assignment_origin: None,
        room_hop_pause: None,
    }
}

fn attach(view: &mut ChatSurface) -> wire::ReviewItem {
    let (bot, _, _) = view.review_subject().unwrap();
    let result = item();
    view.review.pending = None;
    view.restore_review_context(Some(Attachment {
        detail: wire::ReviewDetail {
            replied: None,
            bot: bot.as_uuid(),
            item: result.clone(),
            text: result.preview.clone(),
            offset: 0,
            next: None,
            run: None,
        },
        token: Uuid::new_v4(),
    }));
    result
}

fn idle(view: &mut ChatSurface) {
    view.managed.as_mut().unwrap().snapshot.turns.clear();
    view.attempt = None;
    view.waiting = false;
}

fn dropped_review(code: &str, retryable: bool) -> koru_ai_wire::Failure {
    koru_ai_wire::Failure {
        code: code.into(),
        message: String::new(),
        retryable,
        details: Default::default(),
    }
}

#[test]
fn move_temporarily_hides_the_retry_label() {
    use crate::bot_move::{Badge, Presentation, Progress};
    let (mut chat, _, _) = surface();
    chat.review.failed = true;
    let retry = chat.review_label().unwrap();
    chat.set_bot_move(Some(std::sync::Arc::new(Presentation {
        generation: 1,
        events: vec![],
        progress: Some(Progress {
            badge: Badge::SignIn,
            label: "Waiting".into(),
            name: "Test".into(),
            avatar: 0,
            started: std::time::Instant::now(),
        }),
    })));
    assert!(chat.review_label().is_none());
    chat.set_bot_move(None);
    assert_eq!(chat.review_label(), Some(retry));
}

#[test]
fn replacement_reloads_only_the_current_bot_and_keeps_the_draft() {
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let (bot, thread, _) = view.review_subject().unwrap();
    let first = view.review.pending.as_ref().unwrap().0;
    view.composer.set_text("Do not send this");
    assert!(view.review_response(thread, first, Err(dropped_review("not_allowed", false))));
    assert!(view.review.failed && view.review.retry_read_at.is_none());
    assert_eq!(view.bot_reviews_pending(bot), None);
    assert_eq!(
        view.status.as_deref(),
        Some(t(view.lang, Words::AssignDenied))
    );
    view.bot_connection_changed(BotId::mint());
    assert!(commands.try_recv().is_err());
    view.bot_connection_changed(bot);
    let Command::RoutineReview {
        request,
        command: wire::Command::Reviews { before: None, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    assert_ne!(request, first);
    assert!(!view.review_response(thread, first, Err(dropped_review("forbidden", false))));
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Reviews {
            page: wire::ReviewPage {
                bot: bot.as_uuid(),
                items: vec![],
                count: 0,
                routines: vec![],
                next: None
            }
        })
    ));
    assert!(!view.review.failed && view.review.pending.is_none());
    assert!(view.status.is_none() && view.review_label().is_none());
    assert_eq!(view.bot_reviews_pending(bot), Some(false));
    assert_eq!(view.bot_reviews_pending(BotId::mint()), None);
    assert_eq!(view.composer.text(), "Do not send this");
    assert!(commands.try_recv().is_err());
}

#[test]
fn recovery_does_not_replay_a_mutation_or_clear_an_unrelated_error() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    let first = view.review.pending.as_ref().unwrap().0;
    view.review_response(thread, first, Err(dropped_review("unauthenticated", false)));
    let at = view.review.retry_read_at.unwrap();
    view.retry_review_read(at - Duration::from_millis(1));
    assert!(commands.try_recv().is_err());
    view.retry_review_read(at);
    let Command::RoutineReview { request, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    view.status = Some("Other issue".to_owned());
    view.review_response(
        thread,
        request,
        Ok(wire::Response::Reviews {
            page: wire::ReviewPage {
                bot: bot.as_uuid(),
                items: vec![],
                count: 0,
                routines: vec![],
                next: None,
            },
        }),
    );
    assert_eq!(view.status.as_deref(), Some("Other issue"));
    assert!(view.request_review(wire::Command::SkipReview {
        id: Uuid::new_v4(),
        bot,
        occurrence: Uuid::new_v4(),
        done: false
    }));
    let Command::RoutineReview { request, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    view.review_response(thread, request, Err(dropped_review("offline", true)));
    view.bot_connection_changed(bot);
    view.retry_review_read(at + Duration::from_secs(120));
    assert!(view.review.retry_read_at.is_none());
    assert_eq!(view.review.pending.as_ref().unwrap().0, request);
    assert!(commands.try_recv().is_err());
}

#[test]
fn automatic_review_recovery_is_bounded_and_waits_while_hidden() {
    let (mut view, commands, _) = surface();
    let (_, thread, _) = view.review_subject().unwrap();
    for n in 0..=4 {
        let request = view.review.pending.as_ref().unwrap().0;
        view.review_response(thread, request, Err(dropped_review("offline", true)));
        if n == 4 {
            assert!(view.review.retry_read_at.is_none());
            assert!(view.review.failed);
            break;
        }
        let at = view.review.retry_read_at.unwrap();
        view.review.background = true;
        view.retry_review_read(at);
        assert!(commands.try_recv().is_err());
        view.review.background = false;
        view.retry_review_read(at);
        assert!(matches!(
            commands.try_recv().unwrap(),
            Command::RoutineReview {
                command: wire::Command::Reviews { before: None, .. },
                ..
            }
        ));
    }
}

#[test]
fn context_send_keeps_exact_anchor_through_retry_and_refusal() {
    use koru_ai_wire::bot_threads::Command as C;
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let result = attach(&mut view);
    view.composer.set_text("Send this quote");
    assert!(view.send_composer());
    let (thread, command) = commands
        .try_iter()
        .find_map(|c| match c {
            Command::Engine {
                thread,
                command: c @ C::Send { .. },
            } => Some((thread, c)),
            _ => None,
        })
        .expect("native contextual send");
    assert!(
        matches!(&command, C::Send { in_reply_to: Some(card), body, .. }
        if *card == result.card && body == "Send this quote")
    );
    let failure = |retryable| koru_ai_wire::Failure {
        code: "test_refusal".into(),
        message: "Refused".into(),
        retryable,
        details: Default::default(),
    };
    assert!(view.managed_failed(thread, command.clone(), failure(true)));
    assert_eq!(
        serde_json::to_value(
            view.managed
                .as_ref()
                .unwrap()
                .pending_send
                .as_ref()
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(&command).unwrap()
    );
    assert_eq!(
        view.attached_review().unwrap().detail.item.card,
        result.card
    );
    assert!(view.managed_failed(thread, command, failure(false)));
    assert_eq!(view.composer.text(), "Send this quote");
    assert_eq!(
        view.attached_review().unwrap().detail.item.card,
        result.card
    );
}

#[test]
fn accepted_reply_clears_only_its_selection_and_never_a_newer_draft_or_card() {
    use koru_ai_wire::bot_threads::{Command as C, Response as R};
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let result = attach(&mut view);
    view.composer.set_text("Reply");
    view.send_composer();
    let (thread, id) = commands
        .try_iter()
        .find_map(|c| match c {
            Command::Engine {
                thread,
                command: C::Send { id, .. },
            } => Some((thread, id)),
            _ => None,
        })
        .unwrap();
    let original = view.attached_review().unwrap();
    // Even explicitly reopening the same result creates a new attachment.
    view.restore_review_context(Some(original.clone()));
    view.composer.set_text("Another action");
    assert!(view.managed_reply(
        thread,
        R::Accepted {
            request: id,
            message: Uuid::new_v4(),
            thread: thread.as_uuid(),
            sequence: 1,
            replayed: false
        }
    ));
    assert_eq!(view.composer.text(), "Another action");
    assert_eq!(
        view.attached_review().unwrap().detail.item.card,
        result.card
    );
    let latest = view.attached_review().unwrap();
    view.accepted_review_context(&latest);
    assert!(view.attached_review().is_none());
    assert_eq!(view.composer.text(), "Another action");
}

#[test]
fn queued_context_does_not_inherit_later_selection_and_failed_send_keeps_both_drafts() {
    use koru_ai_wire::bot_threads::Command as C;
    let (mut view, commands, _) = surface();
    let first = attach(&mut view);
    view.composer.set_text("First action");
    assert!(view.queue_composer());
    assert!(view.attached_review().is_none());
    assert!(!view.shown_queue().unwrap().items[0].text_only());
    let second = attach(&mut view);
    view.composer.set_text("Second action");
    idle(&mut view);
    assert!(view.send_queue_head());
    let (thread, command) = commands
        .try_iter()
        .find_map(|c| match c {
            Command::Engine {
                thread,
                command: c @ C::Send { .. },
            } => Some((thread, c)),
            _ => None,
        })
        .unwrap();
    assert!(matches!(&command, C::Send { in_reply_to: Some(card), .. } if *card == first.card));
    view.managed_failed(
        thread,
        command,
        koru_ai_wire::Failure {
            code: "refused".into(),
            message: "Refused".into(),
            retryable: false,
            details: Default::default(),
        },
    );
    assert_eq!(view.composer.text(), "Second action");
    assert_eq!(
        view.attached_review().unwrap().detail.item.card,
        second.card
    );
    let queued = &view.shown_queue().unwrap().items[0];
    assert_eq!(queued.markdown, "First action");
    assert_eq!(
        queued.routine_context.as_ref().unwrap().detail.item.card,
        first.card
    );
}

#[test]
fn loading_context_blocks_send_and_late_chunk_cannot_replace_another_attachment() {
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let (bot, thread, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.open_routine_result(bot, Uuid::new_v4());
    let Command::RoutineReview {
        request,
        command: wire::Command::Review { occurrence, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    view.composer.set_text("Keep this");
    view.send_composer();
    assert_eq!(view.composer.text(), "Keep this");
    assert!(commands.try_recv().is_err());
    let pending = view.review.pending.clone();
    let next = attach(&mut view);
    view.review.pending = pending;
    let mut old = item();
    old.occurrence = occurrence;
    view.review_response(
        thread,
        request,
        Ok(wire::Response::Review {
            detail: wire::ReviewDetail {
                replied: None,
                bot: bot.as_uuid(),
                item: old,
                text: "old".into(),
                offset: 0,
                next: None,
                run: None,
            },
        }),
    );
    assert_eq!(view.attached_review().unwrap().detail.item.card, next.card);
}

#[test]
fn hiding_preserves_uncertain_skip_and_reopening_uses_its_same_identity() {
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let id = Uuid::new_v4();
    assert!(view.request_review(wire::Command::SkipReview {
        id,
        bot,
        occurrence: Uuid::new_v4(),
        done: false,
    }));
    let _ = commands.try_recv().unwrap();
    view.deactivate();
    assert!(view.review.failed);
    assert!(commands.try_recv().is_err());
    let (reader, commands, _updates) = crate::reader::Reader::test_pair();
    view.reader = Some(reader);
    view.resume_reviews();
    assert!(
        matches!(commands.try_recv().unwrap(),Command::RoutineReview { command:wire::Command::SkipReview { id: retry,.. },.. } if id == retry)
    );
    assert!(!view.review.failed);
}

#[test]
fn review_panel_clips_long_results_and_keeps_primitives_nested() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(wire::ReviewDetail {
        replied: None,
        bot: bot.as_uuid(),
        item: item(),
        text: "Retained result.\n".repeat(100),
        offset: 0,
        next: None,
        run: None,
    });
    view.viewport = Rect::new(0.0, 0.0, 420.0, 700.0);
    view.composer_hit_rect = Rect::new(12.0, 600.0, 396.0, 80.0);
    let capture = koru_draw::inspect::Frame::begin(
        1,
        Affine::IDENTITY,
        vello::kurbo::Rect::new(0.0, 0.0, 420.0, 700.0),
    );
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let snapshot = capture.finish();
    let records = &snapshot.records;
    let panel = records
        .iter()
        .position(|r| r.name == "FloatingPanel")
        .unwrap();
    for (i, r) in records.iter().enumerate() {
        if i == panel {
            continue;
        }
        let mut parent = r.parent;
        while let Some(index) = parent {
            if index == panel {
                break;
            }
            parent = records[index].parent;
        }
        assert_eq!(parent, Some(panel), "{} must nest in its panel", r.name);
    }
    assert!(view.review.scroll_max > 0.0);
    let body = view.review.body.unwrap();
    let footer = view.review.footer.unwrap();
    assert!(body.y + body.h <= footer.y);
    assert!(footer.y + footer.h < view.composer_hit_rect.y);
    view.focus = Focus::RoutineReview;
    assert_eq!(
        view.review_key(
            &Key::Named(NamedKey::PageDown),
            None,
            ModifiersState::empty()
        ),
        Some(true)
    );
    assert!(view.review.scroll > 0.0);
    assert_eq!(
        view.review_key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()),
        Some(true)
    );
    assert_eq!(view.focus, Focus::Composer);
    assert!(view.review.selected.is_none());
}

#[test]
fn refresh_and_stale_responses_never_replace_the_selected_context() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let first = item();
    assert!(view.open_routine_result(bot, first.occurrence));
    let Command::RoutineReview { request, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    let detail = wire::ReviewDetail {
        replied: None,
        bot: bot.as_uuid(),
        item: first.clone(),
        text: first.preview.clone(),
        offset: 0,
        next: None,
        run: None,
    };
    assert!(!view.review_response(
        ChatId::new(),
        request,
        Ok(wire::Response::Review {
            detail: detail.clone()
        })
    ));
    assert!(!view.review_response(
        thread,
        Uuid::new_v4(),
        Ok(wire::Response::Review {
            detail: detail.clone()
        })
    ));
    assert!(view.review_response(thread, request, Ok(wire::Response::Review { detail })));
    view.review.stamp = None;
    view.refresh_reviews();
    let _ = view.take_activity();
    let Command::RoutineReview { request, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Reviews {
            page: wire::ReviewPage {
                bot: bot.as_uuid(),
                count: 2,
                items: vec![item(), first.clone()],
                next: None,
                routines: vec![],
            }
        })
    ));
    assert!(
        view.take_activity(),
        "a changed count invalidates the roster summary"
    );
    assert_eq!(
        view.review.selected.as_ref().unwrap().item.occurrence,
        first.occurrence
    );
    assert!(view.review_action(Part::Close));
    assert!(view.review.selected.is_none());
    assert_eq!(view.review.count, 2);
    assert!(
        commands.try_recv().is_err(),
        "opening and closing never consumes a result"
    );
}

#[test]
fn failed_skip_retries_the_same_identity_and_keeps_the_draft() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(wire::ReviewDetail {
        replied: None,
        bot: bot.as_uuid(),
        item: item(),
        text: "result".into(),
        offset: 0,
        next: None,
        run: None,
    });
    view.composer.set_text("use this context");
    assert!(view.review_action(Part::Skip));
    let Command::RoutineReview {
        request,
        command: wire::Command::SkipReview { id, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    let error = koru_ai_wire::Failure {
        code: "unavailable".into(),
        message: "Retry".into(),
        retryable: true,
        details: Default::default(),
    };
    assert!(view.review_response(thread, request, Err(error)));
    assert!(view.review.selected.is_some());
    assert!(view.review_action(Part::Retry));
    let Command::RoutineReview {
        command: wire::Command::SkipReview { id: retried, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(id, retried);
    assert_eq!(view.composer.text(), "use this context");
}

fn detail(bot: BotId, item: &wire::ReviewItem) -> wire::ReviewDetail {
    wire::ReviewDetail {
        replied: None,
        bot: bot.as_uuid(),
        item: item.clone(),
        text: item.preview.clone(),
        offset: 0,
        next: None,
        run: None,
    }
}

#[test]
fn header_counts_the_queue_and_skip_moves_on_to_the_next_result() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let (first, second) = (item(), item());
    view.review.items = vec![first.clone(), second.clone()];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    assert_eq!(
        view.review_parts(),
        vec![
            Part::Next,
            Part::Close,
            Part::Ok,
            Part::RunAgain,
            Part::Skip
        ],
        "nothing before the first result; OK leads the footer and Skip ends it"
    );

    assert!(view.review_action(Part::Skip));
    let Command::RoutineReview {
        request,
        command: wire::Command::SkipReview { id, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    let mut skipped = first.clone();
    skipped.review = Some("skipped".into());
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::SkippedReview {
            request: id,
            item: skipped,
            replayed: false,
        })
    ));
    assert!(view.review.open, "the card stays to show what is next");
    let _ = view.take_activity();
    let Command::RoutineReview {
        request,
        command: wire::Command::Reviews { before: None, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Reviews {
            page: wire::ReviewPage {
                bot: bot.as_uuid(),
                count: 1,
                items: vec![second.clone()],
                next: None,
                routines: vec![],
            }
        })
    ));
    let Command::RoutineReview {
        command: wire::Command::Review { occurrence, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(
        occurrence, second.occurrence,
        "the next result took its place"
    );
}

#[test]
fn a_card_closed_during_skip_stays_closed() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let first = item();
    view.review.items = vec![first.clone(), item()];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    assert!(view.review_action(Part::Skip));
    let Command::RoutineReview {
        request,
        command: wire::Command::SkipReview { id, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    assert!(view.review_action(Part::Close));
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::SkippedReview {
            request: id,
            item: first,
            replayed: false,
        })
    ));
    assert!(!view.review.open);
}

#[test]
fn an_attached_card_names_the_bot_in_the_composer_hint() {
    let (mut view, _, _) = surface();
    assert_eq!(view.review_placeholder(), None);
    attach(&mut view);
    let name = view
        .managed
        .as_ref()
        .unwrap()
        .snapshot
        .conversation
        .label
        .bot_name
        .clone();
    let hint = view.review_placeholder().unwrap();
    assert!(
        hint.starts_with(&format!(
            "Ask {name} about this, or tell it what to do instead"
        )),
        "{hint}"
    );
    // The card's keys follow, from the registry, where hints are shown.
    if koru_keys::hint::shown(koru_keys::Section::Guide) {
        assert!(hint.ends_with("to move · Alt+N to skip"), "{hint}");
    }
}

#[test]
fn escape_lets_a_selection_go_then_closes_the_card_from_the_composer() {
    let (mut view, _, _) = surface();
    attach(&mut view);
    view.focus = Focus::Composer;
    view.composer.set_text("a draft");
    view.review.selection = Some((0, 3));
    let escape = Key::Named(NamedKey::Escape);
    assert_eq!(
        view.review_key(&escape, None, ModifiersState::empty()),
        Some(true)
    );
    assert!(view.review.open, "the first Escape takes the selection");
    assert!(view.review.selection.is_none());
    assert_eq!(
        view.review_key(&escape, None, ModifiersState::empty()),
        Some(true)
    );
    assert!(!view.review.open);
    assert_eq!(view.composer.text(), "a draft", "the draft stays");
}

#[test]
fn a_selection_in_the_result_offers_add_to_chat_over_the_card() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(wire::ReviewDetail {
        text: "Rates held steady this morning.".into(),
        ..detail(bot, &item())
    });
    view.viewport = Rect::new(0.0, 0.0, 420.0, 700.0);
    view.composer_hit_rect = Rect::new(12.0, 600.0, 396.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let words = view.review.words_at.unwrap();
    let (y, x0, x1) = (words.y + 4.0, words.x + 1.0, words.x + 60.0);
    assert_eq!(view.review_press(x0, y), Some(true));
    assert!(view.review_pointer((x0, y), x1, y));
    assert!(view.review_release());
    assert!(view.review_selected_text().is_some());
    view.draw_add_pill(&mut Scene::new(), Affine::IDENTITY, false);
    assert!(view.add_pill.rect().is_none(), "not over the transcript");
    view.draw_add_pill(&mut Scene::new(), Affine::IDENTITY, true);
    let pill = view.add_pill.rect().expect("offered over the card");
    assert!(pill.y + pill.h <= words.y, "just above the selected line");
    assert!(view.add_selection_to_chat());
    assert!(view.review_selected_text().is_none());
    assert!(
        view.composer.text().contains("Rates"),
        "quoted into the message"
    );
}

#[test]
fn a_result_reopened_from_a_reply_has_no_queue_position_and_next_starts_the_queue() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let mut handled = item();
    handled.review = Some("handled".into());
    view.review.items = vec![item()];
    view.review.count = 1;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &handled));
    // Run again stays on a reopened result: the Routine can still run.
    assert_eq!(
        view.review_parts(),
        vec![Part::Next, Part::Close, Part::RunAgain]
    );
}

#[test]
fn skip_keeps_the_card_showing_its_result_until_the_next_one_arrives() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let (first, second) = (item(), item());
    view.review.items = vec![first.clone(), second.clone()];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    view.review.shown = view.review.selected.clone();
    assert!(view.review_action(Part::Skip));
    let Command::RoutineReview {
        request,
        command: wire::Command::SkipReview { id, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!()
    };
    let mut skipped = first.clone();
    skipped.review = Some("skipped".into());
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::SkippedReview {
            request: id,
            item: skipped,
            replayed: false,
        })
    ));
    // Between the skip and the next result the card keeps its words: it
    // never empties to a loading line, so it does not flicker.
    assert!(
        view.review.selected.is_none(),
        "nothing is attached meanwhile"
    );
    assert!(!view.review_send_ready());
    let (_, words) = view.review_words();
    assert_eq!(words, first.preview);
    let _ = view.take_activity();
    let Command::RoutineReview { request, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Reviews {
            page: wire::ReviewPage {
                bot: bot.as_uuid(),
                count: 1,
                items: vec![second.clone()],
                next: None,
                routines: vec![],
            }
        })
    ));
    assert_eq!(view.review_words().1, first.preview, "still the old words");
    let Command::RoutineReview { request, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Review {
            detail: detail(bot, &second)
        })
    ));
    assert_eq!(view.review_words().1, second.preview);
}

#[test]
fn alt_n_skips_and_the_arrows_step_only_when_no_caret_needs_them() {
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let (first, second) = (item(), item());
    view.review.items = vec![first.clone(), second.clone()];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    view.focus = Focus::Composer;
    let right = Key::Named(NamedKey::ArrowRight);

    // A draft keeps its caret's arrow.
    view.composer.set_text("a draft");
    assert_eq!(view.review_key(&right, None, ModifiersState::empty()), None);
    assert!(commands.try_recv().is_err());

    view.composer.set_text("");
    assert_eq!(
        view.review_key(&right, None, ModifiersState::empty()),
        Some(true)
    );
    let Command::RoutineReview {
        command: wire::Command::Review { occurrence, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("next result")
    };
    assert_eq!(occurrence, second.occurrence);

    view.review.pending = None;
    view.review.selected = Some(detail(bot, &second));
    // *Next*, at Alt+N (2026-11-30).
    let n = Key::Character("n".into());
    assert_eq!(
        view.review_key(&n, Some("n"), ModifiersState::ALT),
        Some(true)
    );
    assert!(matches!(
        commands.try_recv().unwrap(),
        Command::RoutineReview {
            command: wire::Command::SkipReview { occurrence, .. },
            ..
        } if occurrence == second.occurrence
    ));
}

#[test]
fn a_long_result_is_read_to_its_end_before_it_is_copied() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let first = item();
    view.review.open = true;
    view.review.selected = Some(wire::ReviewDetail {
        next: Some(4),
        text: "Part".into(),
        ..detail(bot, &first)
    });
    assert!(view.review_action(Part::Copy));
    let Command::RoutineReview {
        request,
        command: wire::Command::Review { offset: 0, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("read from the start")
    };
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Review {
            detail: wire::ReviewDetail {
                next: Some(4),
                text: "Part".into(),
                ..detail(bot, &first)
            }
        })
    ));
    let Command::RoutineReview {
        command: wire::Command::Review { offset: 4, .. },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("then the rest")
    };
    assert_eq!(
        view.review.selected.as_ref().unwrap().text,
        "Part",
        "copying does not move the card"
    );
}

#[test]
fn save_names_the_page_after_the_routine_and_saves_by_occurrence() {
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let first = item();
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    assert!(view.review_action(Part::Save));
    let reply = MessageId::from_uuid(first.reply);
    assert_eq!(view.destination_open, Some(reply));
    assert_eq!(view.save_name.value(), "Pricing");
    assert!(view.save_bot_reply(reply));
    let Command::RoutineReview {
        command: wire::Command::SaveReview {
            occurrence, title, ..
        },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("save by occurrence")
    };
    assert_eq!((occurrence, title.as_str()), (first.occurrence, "Pricing"));
    assert!(view.destination_open.is_none());
}

#[test]
fn moving_onto_a_card_control_repaints_at_once_and_skip_has_its_tooltip() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &item()));
    view.viewport = Rect::new(0.0, 0.0, 420.0, 700.0);
    view.composer_hit_rect = Rect::new(12.0, 600.0, 396.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let (_, skip, _) = *view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::Skip)
        .unwrap();
    let outside = (skip.x - 200.0, skip.y - 200.0);
    let inside = (skip.x + skip.w / 2.0, skip.y + skip.h / 2.0);
    assert!(
        view.review_pointer(outside, inside.0, inside.1),
        "entering a control asks for a frame"
    );
    assert!(!view.review_pointer(inside, inside.0 + 1.0, inside.1));
    assert_eq!(
        view.review_tooltip_at(inside.0, inside.1).unwrap().label,
        "Next"
    );
}

#[test]
fn only_the_review_badge_caps_the_count() {
    let (mut view, _, _) = surface();
    for (count, label) in [(99, "99"), (100, "99+"), (101, "99+")] {
        view.review.count = count;
        assert_eq!(view.review_label().as_deref(), Some(label));
        assert_eq!(view.review_total(), count);
    }
}

#[test]
fn a_result_reopened_from_a_reply_is_a_reminder_with_no_pill_or_queue_keys() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let mut handled = item();
    handled.review = Some("handled".into());
    view.review.count = 0;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &handled));
    assert_eq!(view.review_label(), None, "nothing waiting: no pill");
    let hint = view.review_placeholder().unwrap();
    assert!(!hint.contains("to skip"), "nothing to skip: {hint}");
    view.focus = Focus::Composer;
    assert_eq!(
        view.review_key(&Key::Named(NamedKey::Tab), None, ModifiersState::SHIFT),
        Some(true),
        "the card is still reached from the composer"
    );
    assert_eq!(view.focus, Focus::RoutineReview);
    view.review.count = 2;
    assert!(
        view.review_label().is_some(),
        "a waiting result brings it back"
    );
}

/// **The card draws its result as the chat draws a reply** (2026-11-23):
/// Markdown blocks, not their source — and a selection reads the words as
/// shown, across blocks.
#[test]
fn the_card_draws_its_result_as_markdown_and_selects_across_blocks() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(wire::ReviewDetail {
        text: "**Leading stories**\n\n- Rates held.\n- Chips rallied.".into(),
        ..detail(bot, &item())
    });
    view.viewport = Rect::new(0.0, 0.0, 420.0, 700.0);
    view.composer_hit_rect = Rect::new(12.0, 600.0, 396.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let words = view.review.words.as_ref().unwrap();
    assert!(words.blocks.len() >= 2, "a heading line and a list");
    assert!(
        !words.text.contains("**"),
        "no Markdown source: {}",
        words.text
    );
    assert!(words.text.starts_with("Leading stories"));
    let at = view.review.words_at.unwrap();
    let last = words.blocks.last().unwrap();
    let (from, to) = (
        (at.x + 1.0, at.y + 4.0),
        (at.x + 300.0, at.y + last.top + last.block.height() - 2.0),
    );
    assert_eq!(view.review_press(from.0, from.1), Some(true));
    assert!(view.review_pointer(from, to.0, to.1));
    assert!(view.review_release());
    let selected = view.review_selected_text().unwrap();
    assert!(selected.contains("Leading stories") && selected.contains("Chips"));
    assert!(!selected.contains("**"));
}

/// **The name prompt hangs from the Save icon that opened it** (2026-11-23).
#[test]
fn saving_from_the_card_opens_the_name_prompt_at_its_save_icon() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &item()));
    view.viewport = Rect::new(0.0, 0.0, 900.0, 700.0);
    view.conversation_hit_rect = Rect::new(0.0, 40.0, 900.0, 550.0);
    view.composer_hit_rect = Rect::new(100.0, 600.0, 700.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let (_, icon, _) = *view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::Save)
        .unwrap();
    let (x, y) = icon.centre();
    assert!(view.mouse_down(x, y));
    assert!(view.destination_open.is_some());
    view.draw(&mut Scene::new(), Affine::IDENTITY);
    let (panel, field, _) = view.save_popover();
    let (x, y) = field.centre();
    assert!(view.mouse_down(x, y));
    assert_eq!(view.focus, Focus::SaveName);
    assert!(
        panel.y + panel.h <= icon.y,
        "above the icon, clear of the composer"
    );
    // At the footer's end since the tools moved there (2026-11-29): it
    // starts at the icon where there is room, and otherwise still spans it.
    assert!(
        panel.x <= icon.x + 1.0 && panel.x + panel.w >= icon.x + icon.w - 1.0,
        "over the icon"
    );
    view.review.open = false;
    view.review.targets.clear();
    let (centred, _, _) = view.save_popover();
    assert!(
        (centred.x + centred.w * 0.5 - 450.0).abs() < 1.0,
        "no icon: centred"
    );
}

/// **Done leads the footer and settles the result as handled** (2026-11-23):
/// `Done Skip … [copy] [save]` since the footer of the canvas's *Structured
/// brief* (2026-11-29), and pressing it sends the same command as Skip with
/// `done`, so the card moves on the same way.
#[test]
fn ok_leads_the_footer_and_settles_the_result_as_handled() {
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let first = item();
    view.review.items = vec![first.clone()];
    view.review.count = 1;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    view.viewport = Rect::new(0.0, 0.0, 900.0, 700.0);
    view.composer_hit_rect = Rect::new(100.0, 600.0, 700.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let at = |part: Part| {
        view.review
            .targets
            .iter()
            .find(|(p, _, _)| *p == part)
            .map(|(_, rect, _)| *rect)
            .unwrap_or_else(|| panic!("{part:?} drawn"))
    };
    let (ok, copy, save, skip) = (at(Part::Ok), at(Part::Copy), at(Part::Save), at(Part::Skip));
    assert!(
        ok.x < skip.x && skip.x < copy.x && copy.x < save.x,
        "Done Skip … [copy] [save]"
    );
    let parts = view.review_parts();
    let position = |part| parts.iter().position(|p| *p == part).unwrap();
    assert!(
        position(Part::Ok) < position(Part::Skip),
        "the keyboard meets OK first"
    );
    while commands.try_recv().is_ok() {}
    assert!(view.review_action(Part::Ok));
    let Command::RoutineReview {
        command: wire::Command::SkipReview {
            occurrence, done, ..
        },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("a settle");
    };
    assert_eq!(occurrence, first.occurrence);
    assert!(done, "handled, not skipped");
}

/// **The review is a page, spaced as the canvas's *Full Page Card***
/// (Steven, 2026-12-02: "copy in that way, pay attention to spacing"). It
/// takes the conversation down to 12 above the composer. Its bar holds
/// *Back to chat* and the pager, their glyphs on the reading column's edges
/// with their plates 4 outside them. *Edit routine* sits in the heading.
/// The words run the column's width and start under the heading's 32. The
/// decisions are 16 under the rule, at the column's start, and end where
/// the page does. *Back to chat* and Escape close it, and there are no side
/// arrows.
#[test]
fn the_review_is_a_page_spaced_as_the_canvas_draws_it() {
    let (mut view, _commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let first = item();
    let second = wire::ReviewItem {
        occurrence: Uuid::new_v4(),
        ..first.clone()
    };
    view.review.items = vec![first.clone(), second];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 800.0);
    let composer = Rect::new(160.0, 700.0, 680.0, 80.0);
    view.composer_hit_rect = composer;
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let at = |part: Part| {
        view.review
            .targets
            .iter()
            .find(|(p, _, _)| *p == part)
            .map(|(_, rect, _)| *rect)
            .unwrap_or_else(|| panic!("{part:?} drawn"))
    };
    let close = |a: f32, b: f32| (a - b).abs() < 0.5;
    let panel = view.review.panel.expect("the page is drawn");
    let header = view.review.header.unwrap();
    let footer = view.review.footer.unwrap();
    let words = view.review.words_at.expect("the result's words are drawn");
    let (right, edge) = (composer.x + composer.w, Space::S1.px(Profile::Desktop));

    assert!(close(panel.y, view.viewport.y) && close(panel.w, view.viewport.w));
    assert!(
        close(panel.y + panel.h, composer.y - 12.0),
        "12 above the composer"
    );
    let back = at(Part::Close);
    assert!(
        close(back.x, composer.x - edge),
        "Back to chat's arrow on the edge"
    );
    assert!(close(back.y, panel.y + 8.0), "8 above the bar's controls");
    let next = at(Part::Next);
    assert!(
        close(next.x + next.w, right + edge),
        "the pager ends on the edge"
    );
    assert!(close(at(Part::Previous).y, back.y), "one bar");
    let edit = at(Part::EditRoutine);
    assert!(
        edit.y > back.y + back.h + 32.0,
        "the heading 32 under the bar"
    );
    assert!(
        edit.y + edit.h < header.y + header.h,
        "Edit routine in the heading"
    );
    assert!(close(words.x, composer.x) && close(words.w, composer.w));
    assert!(
        close(words.y, header.y + header.h),
        "the words start under 32"
    );
    let ok = at(Part::Ok);
    assert!(
        close(ok.x, composer.x),
        "the decisions start at the column's"
    );
    assert!(close(footer.x, composer.x) && close(footer.w, composer.w));
    assert!(close(ok.y, footer.y + 16.0), "16 under the rule");
    assert!(
        close(ok.y + ok.h, panel.y + panel.h),
        "and end where the page does"
    );
    assert!(view.review.sides.is_empty(), "the pager, not side arrows");

    assert!(view.review_action(Part::Close), "Back to chat");
    assert!(!view.review.open);
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    view.review_key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty());
    assert!(!view.review.open, "Escape closes the page");
}

/// **Run again** (Steven, 2026-11-24: "we should add a retry on the card").
/// It sits before Skip, runs the Routine at the revision the result
/// carries, and once the run has started the waiting result is settled as
/// seen — the new run brings its own card.
#[test]
fn run_again_reruns_the_routine_then_settles_the_result() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    let result = item();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &result));
    let parts: Vec<Part> = view
        .review_actions()
        .into_iter()
        .map(|(p, _, _)| p)
        .collect();
    assert_eq!(parts, vec![Part::Ok, Part::RunAgain, Part::Skip]);
    assert!(view.review_action(Part::RunAgain));
    let Command::RoutineReview {
        request,
        command:
            wire::Command::RunNow {
                id,
                routine,
                revision,
                ..
            },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("Run again is RunNow")
    };
    assert_eq!((routine, revision), (result.routine, 3));
    let occurrence = wire::Occurrence {
        run: None,
        id: Uuid::new_v4(),
        routine,
        definition_revision: 3,
        occurrence_ms: 2,
        manual: true,
        state: "queued".into(),
        reason: None,
        message: None,
        reply: None,
        card: None,
        recorded_at_ms: 2,
        updated_at_ms: 2,
        preview: None,
        review: None,
    };
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Started {
            request: id,
            occurrence,
            replayed: false,
        })
    ));
    let Command::RoutineReview {
        command: wire::Command::SkipReview {
            occurrence, done, ..
        },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("the waiting result is settled")
    };
    assert_eq!((occurrence, done), (result.occurrence, true));
}

fn quote_card() -> koru_ai_core::bots::ResultCard {
    serde_json::from_value(serde_json::json!({
        "title": "A journalist asked for a quote on local-first apps",
        "body": "Their deadline is 9:00 PM.",
        "documents": [{"document": Uuid::from_u128(9), "label": "Market digest", "detail": "Doc · 1 page"}],
        "draft": {"text": "Local-first means your notes live on your machine."},
        "actions": [
            {"id": "send", "label": "Send quote", "primary": true},
            {"id": "rewrite", "label": "Rewrite"}
        ]
    }))
    .unwrap()
}

/// **A Bot's card on the result** (Steven, 2026-11-24: "The action card
/// should have a primary action and secondary actions"). Its answers take
/// OK's place in the Bot's order, the draft can be moved into the composer
/// and edited, its words lead the result, and a press is the person's
/// reply to that result — the button's words and the draft as left — after
/// which the result is settled as seen.
#[test]
fn a_card_answers_with_its_own_buttons_and_the_edited_draft() {
    use koru_ai_wire::bot_threads::Command as C;
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let (bot, _, _) = view.review_subject().unwrap();
    let mut result = item();
    result.shown_card = Some(quote_card());
    view.review.pending = None;
    view.restore_review_context(Some(Attachment {
        detail: detail(bot, &result),
        token: Uuid::new_v4(),
    }));
    let actions: Vec<_> = view
        .review_actions()
        .into_iter()
        .map(|(part, label, primary)| (part, label, primary))
        .collect();
    assert_eq!(
        actions.iter().map(|(p, _, _)| *p).collect::<Vec<_>>(),
        vec![Part::Action(0), Part::Action(1), Part::RunAgain, Part::Skip],
        "the card's answers take OK's place; Not now is Skip"
    );
    assert_eq!((actions[0].1.as_str(), actions[0].2), ("Send quote", true));
    let (_, words) = view.review_words();
    assert!(words.starts_with("### A journalist asked"), "{words}");
    assert!(words.contains("> Local-first means"), "{words}");
    assert!(words.ends_with(&result.preview), "the Bot's words follow");

    view.composer.set_text("half a thought");
    assert!(view.review_action(Part::EditDraft));
    assert_eq!(
        view.composer.text(),
        "Local-first means your notes live on your machine."
    );
    view.composer
        .set_text("Local-first means your notes live with you.");
    assert!(view.review_action(Part::Action(0)));
    let body = commands
        .try_iter()
        .find_map(|c| match c {
            Command::Engine {
                command: C::Send {
                    body, in_reply_to, ..
                },
                ..
            } if in_reply_to == Some(result.card) => Some(body),
            _ => None,
        })
        .expect("the press is the person's reply to the result");
    assert_eq!(
        body,
        "Send quote [send]\n\nLocal-first means your notes live with you."
    );
    assert!(matches!(
        view.review.pending.as_ref().map(|(_, c)| c),
        Some(wire::Command::SkipReview { done: true, occurrence, .. }) if *occurrence == result.occurrence
    ));
}

/// The card's document row opens that document.
#[test]
fn a_card_document_opens_it() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    let mut result = item();
    result.shown_card = Some(quote_card());
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &result));
    assert!(view.review_action(Part::Open(0)));
    assert!(!view.review_action(Part::Open(1)), "no second document");
}

fn waiting(options: &[&str], available: bool) -> wire::ReviewItem {
    let mut question = item();
    let id = Uuid::new_v4();
    question.occurrence = id;
    question.review = Some("question".into());
    question.question = Some(wire::WaitingQuestion {
        id,
        thread: ChatId::new(),
        prompt: serde_json::from_value(serde_json::json!({
            "kind": "questions",
            "questions": [{
                "id": "q1",
                "question": "Pay the hosting invoice, $84.20?",
                "options": options.iter().map(|l| serde_json::json!({"label": l, "description": "Sample"})).collect::<Vec<_>>()
            }],
            "blocking": true,
            "delivery": "in_turn"
        }))
        .unwrap(),
        provider_available: available,
        peer: None,
        thread_kind: Some("routine".into()),
    });
    question
}

/// **A question from a Routine run is answered from the queue** (Steven,
/// 2026-11-24: the dot stayed with nothing to open). The card shows it
/// without a read, its options are the buttons, the first the Bot's pick;
/// a press is the same answer its conversation's card sends, Skip
/// declines, and the item leaves the queue at once.
#[test]
fn a_waiting_question_is_answered_from_the_card() {
    use koru_ai_wire::bot_threads::{Answer, Command as C, QuestionAnswerValue};
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    let asked = waiting(&["Pay it", "Hold"], true);
    let later = waiting(&["Yes", "No"], true);
    view.review.pending = None;
    view.review.items = vec![asked.clone(), later.clone()];
    view.review.count = 2;
    assert!(view.open_routine_result(bot, asked.occurrence));
    assert!(view.review.pending.is_none(), "a question needs no read");
    assert!(
        view.review_words()
            .1
            .starts_with("### Pay the hosting invoice")
    );
    let actions = view.review_actions();
    assert_eq!(
        actions
            .iter()
            .map(|(p, l, primary)| (*p, l.as_str(), *primary))
            .collect::<Vec<_>>(),
        vec![
            (Part::Action(0), "Pay it", true),
            (Part::Action(1), "Hold", false),
            (Part::Skip, "Next", false)
        ]
    );
    assert!(view.review_action(Part::Action(1)));
    let Command::Engine {
        thread,
        command:
            C::Answer {
                question,
                answer:
                    Answer::Questions {
                        answers: Some(answers),
                    },
                ..
            },
    } = commands.try_recv().unwrap()
    else {
        panic!("the question's own answer")
    };
    let waiting_on = asked.question.as_ref().unwrap();
    assert_eq!((thread, question), (waiting_on.thread, waiting_on.id));
    assert_eq!(answers[0].question_id, "q1");
    assert!(matches!(&answers[0].value, QuestionAnswerValue::Option { label } if label == "Hold"));
    assert_eq!(view.review.count, 1);
    assert_eq!(
        view.review_displayed().map(|d| d.item.occurrence),
        Some(later.occurrence),
        "the card moves on"
    );
    assert!(view.review_action(Part::Skip));
    assert!(matches!(
        commands.try_recv().unwrap(),
        Command::Engine {
            command: C::Answer {
                answer: Answer::Questions { answers: None },
                ..
            },
            ..
        }
    ));
    assert_eq!(view.review.count, 0);
    assert!(!view.review.open, "nothing waits: the card shuts");
}

/// A question the card cannot answer — its Bot no longer listening, or
/// more than options — offers its conversation instead.
#[test]
fn a_question_the_card_cannot_answer_opens_its_conversation() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    let asked = waiting(&["Pay it"], false);
    view.review.pending = None;
    view.review.items = vec![asked.clone()];
    assert!(view.open_routine_result(bot, asked.occurrence));
    assert_eq!(
        view.review_actions()
            .iter()
            .map(|(p, _, _)| *p)
            .collect::<Vec<_>>(),
        vec![Part::OpenConversation, Part::Skip]
    );
    assert!(view.review_action(Part::OpenConversation));
    assert_eq!(
        view.take_open_bot_conversation().map(|(_, _, chat)| chat),
        Some(asked.question.unwrap().thread)
    );
}

#[test]
fn between_bots_approval_card_humanizes_koru_tool_and_offers_open_conversation() {
    use koru_ai_wire::bot_threads::{Answer, ApprovalDecision, Command as C};
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    let thread = ChatId::new();
    let qid = Uuid::new_v4();
    let once_id = Uuid::new_v4().to_string();
    let always_id = Uuid::new_v4().to_string();
    let no_id = Uuid::new_v4().to_string();
    let approval = wire::ReviewItem {
        occurrence: qid,
        routine: Uuid::nil(),
        name: "Chief of Staff".into(),
        card: Uuid::nil(),
        reply: Uuid::nil(),
        published_at_ms: 1,
        review: Some("question".into()),
        preview: "mcp__koru_run__message_bot".into(),
        truncated: false,
        revision: 0,
        shown_card: None,
        question: Some(wire::WaitingQuestion {
            id: qid,
            thread,
            prompt: serde_json::from_value(serde_json::json!({
                "kind": "approval",
                "summary": "mcp__koru_run__message_bot",
                "choices": [
                    { "id": once_id, "label": "Yes", "intent": "allow" },
                    { "id": always_id, "label": "Yes, and don't ask again", "intent": "allow_remembered" },
                    { "id": no_id, "label": "No", "intent": "reject" }
                ]
            }))
            .unwrap(),
            provider_available: true,
            peer: Some("Chief of Staff".into()),
            thread_kind: Some("between_bots".into()),
        }),
        failed_start: None,
        assignment_origin: None,
        room_hop_pause: None,
    };
    view.review.pending = None;
    view.review.items = vec![approval];
    view.review.count = 1;
    assert!(view.open_routine_result(bot, qid));
    let words = view.review_words().1;
    assert!(
        words.contains("Waiting for you in its conversation with Chief of Staff."),
        "body explains which conversation waits: {words}"
    );
    assert!(
        words.contains("Message another Bot"),
        "raw mcp__koru_run__message_bot is humanized: {words}"
    );
    assert!(!words.contains("mcp__koru_run__message_bot"));
    assert_eq!(
        review_item_title(view.lang, &view.review_displayed().unwrap().item),
        "Conversation with Chief of Staff"
    );
    assert!(
        view.review_edit().is_none(),
        "not a Routine: no Edit routine"
    );
    let actions = view.review_actions();
    assert_eq!(
        actions
            .iter()
            .map(|(p, l, primary)| (*p, l.as_str(), *primary))
            .collect::<Vec<_>>(),
        vec![
            (Part::Action(0), "Yes", true),
            (Part::Action(1), "Yes, and don't ask again", false),
            (Part::Action(2), "No", false),
            (Part::OpenConversation, "Open conversation", false),
        ]
    );
    assert!(view.review_action(Part::OpenConversation));
    assert_eq!(
        view.take_open_bot_conversation().map(|(_, _, chat)| chat),
        Some(thread)
    );
    assert!(view.review_action(Part::Action(0)));
    let Command::Engine {
        thread: sent_thread,
        command:
            C::Answer {
                question,
                answer:
                    Answer::Approval {
                        decision: ApprovalDecision::Approve,
                        choice: Some(choice),
                    },
                ..
            },
    } = commands.try_recv().unwrap()
    else {
        panic!("approval answer sent to waiting conversation")
    };
    assert_eq!(
        (sent_thread, question, choice.to_string()),
        (thread, qid, once_id)
    );
    assert_eq!(view.review.count, 0);
}

#[test]
fn failed_start_card_offers_retry_open_conversation_and_stop() {
    use koru_ai_wire::bot_threads::Command as C;
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    let thread = ChatId::new();
    let turn = Uuid::new_v4();
    let worker = Uuid::new_v4();
    let stalled = wire::ReviewItem {
        occurrence: turn,
        routine: Uuid::nil(),
        name: "Chief of Staff".into(),
        card: Uuid::nil(),
        reply: Uuid::nil(),
        published_at_ms: 1,
        review: Some("failed_start".into()),
        preview: String::new(),
        truncated: false,
        revision: 0,
        shown_card: None,
        question: None,
        assignment_origin: None,
        room_hop_pause: None,
        failed_start: Some(wire::FailedStart {
            turn,
            generation: 1,
            worker: Some(worker),
            session: None,
            thread,
            reason: "provider".into(),
            peer: Some("Chief of Staff".into()),
            thread_kind: Some("between_bots".into()),
        }),
    };
    view.review.pending = None;
    view.review.items = vec![stalled];
    view.review.count = 1;
    assert!(view.open_routine_result(bot, turn));
    assert_eq!(
        view.review_words().1,
        "This Bot couldn't start in its conversation with Chief of Staff."
    );
    assert_eq!(
        view.review_actions()
            .iter()
            .map(|(p, _, primary)| (*p, *primary))
            .collect::<Vec<_>>(),
        vec![
            (Part::Retry, true),
            (Part::OpenConversation, false),
            (Part::StopWaiting, false),
        ]
    );
    assert!(view.review_action(Part::Retry));
    let Command::Engine {
        thread: sent_thread,
        command: C::Retry { turn: retried, .. },
    } = commands.try_recv().unwrap()
    else {
        panic!("Retry sent to stalled conversation")
    };
    assert_eq!((sent_thread, retried), (thread, turn));
    assert_eq!(view.review.count, 0);
}

#[test]
fn run_ended_review_card_says_stopped_unexpectedly_not_could_not_start() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    let thread = ChatId::new();
    let turn = Uuid::new_v4();
    let worker = Uuid::new_v4();
    let stalled = wire::ReviewItem {
        occurrence: turn,
        routine: Uuid::nil(),
        name: "Chief of Staff".into(),
        card: Uuid::nil(),
        reply: Uuid::nil(),
        published_at_ms: 1,
        review: Some("failed_start".into()),
        preview: String::new(),
        truncated: false,
        revision: 0,
        shown_card: None,
        question: None,
        assignment_origin: None,
        room_hop_pause: None,
        failed_start: Some(wire::FailedStart {
            turn,
            generation: 1,
            worker: Some(worker),
            session: None,
            thread,
            reason: "run_ended".into(),
            peer: Some("Chief of Staff".into()),
            thread_kind: Some("between_bots".into()),
        }),
    };
    view.review.pending = None;
    view.review.items = vec![stalled];
    view.review.count = 1;
    assert!(view.open_routine_result(bot, turn));
    assert_eq!(
        view.review_words().1,
        "This Bot stopped unexpectedly in its conversation with Chief of Staff."
    );
}

fn share(
    routine: Uuid,
    name: &str,
    results: u64,
    questions: u64,
    newest_ms: i64,
) -> wire::RoutineShare {
    wire::RoutineShare {
        routine,
        name: name.into(),
        revision: 3,
        enabled: true,
        results,
        questions,
        newest_ms,
        next_due_ms: None,
    }
}

/// A card open on `first`, with `shares` waiting behind it.
fn queued(
    view: &mut ChatSurface,
    first: &wire::ReviewItem,
    count: u64,
    shares: Vec<wire::RoutineShare>,
) {
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.items = vec![first.clone()];
    view.review.count = count;
    view.review.routines = shares;
    view.review.selected = Some(wire::ReviewDetail {
        replied: None,
        bot: bot.as_uuid(),
        item: first.clone(),
        text: first.preview.clone(),
        offset: 0,
        next: None,
        run: None,
    });
}

/// **Clearing many at once** (Steven, 2026-11-24): the count opens a menu
/// of where the cards come from; one Routine's are shown on their own, and
/// cleared after one confirmation that can also pause the Routine.
#[test]
fn the_count_shows_one_routine_and_clears_it_after_a_confirmation() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    let first = item();
    let routine = first.routine;
    let shares = vec![
        share(routine, "Test card: Review", 298, 0, 50),
        share(Uuid::new_v4(), "Mentions of Koru", 2, 1, 60),
    ];
    queued(&mut view, &first, 301, shares.clone());
    let _ = commands.try_iter().count();

    // The count is a menu: every Routine, each one, then Clear all.
    assert!(view.review_count_menu());
    assert!(view.review_parts().contains(&Part::Count));
    assert!(view.review_action(Part::Count));
    assert!(view.review.menu);
    assert_eq!(
        view.review_parts(),
        vec![Part::Show(0), Part::Show(1), Part::Show(2), Part::ClearAll]
    );

    // One Routine's cards, read on their own.
    let position = view.review_position();
    assert!(view.review_action(Part::Show(1)));
    assert_eq!(view.review_position(), position);
    assert!(view.review_count_menu());
    assert!(!view.review.menu);
    let Command::RoutineReview {
        request,
        command:
            wire::Command::Reviews {
                before: None,
                routine: Some(only),
                ..
            },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("one Routine's cards are read")
    };
    assert_eq!(only, routine);
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Reviews {
            page: wire::ReviewPage {
                bot: bot.as_uuid(),
                count: 298,
                items: vec![first.clone()],
                next: None,
                routines: shares.clone(),
            }
        })
    ));
    let Command::RoutineReview { request, .. } = commands.try_recv().unwrap() else {
        panic!("the first of them opens")
    };
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Review {
            detail: wire::ReviewDetail {
                replied: None,
                bot: bot.as_uuid(),
                item: first.clone(),
                text: first.preview.clone(),
                offset: 0,
                next: None,
                run: None,
            }
        })
    ));
    assert_eq!(view.review_label().as_deref(), Some("99+"));
    assert_eq!(view.review_total(), 301, "all Routines still count");
    assert!(view.review_parts().contains(&Part::ClearThese));

    // Clear these: a confirmation first, which Cancel leaves untouched.
    assert!(view.review_action(Part::ClearThese));
    let (_, words) = view.review_words();
    assert!(
        words.contains("Clear 298 cards from Test card: Review?"),
        "{words}"
    );
    assert!(words.contains("skipped, not answered"), "{words}");
    let actions: Vec<_> = view
        .review_actions()
        .into_iter()
        .map(|(part, _, _)| part)
        .collect();
    assert_eq!(
        actions,
        vec![Part::ConfirmClear, Part::CancelClear, Part::ConfirmPause]
    );
    assert!(view.review_action(Part::CancelClear));
    assert!(view.review.confirm.is_none());
    assert!(commands.try_recv().is_err(), "Cancel clears nothing");

    // Clear and pause: the clear goes through the newest result counted,
    // then the Routine is paused at its revision.
    assert!(view.review_action(Part::ClearThese));
    assert!(view.review_action(Part::ConfirmPause));
    let Command::RoutineReview {
        request,
        command:
            wire::Command::ClearReviews {
                id,
                routine: Some(cleared),
                through_ms: Some(50),
                ..
            },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("the clear is sent")
    };
    assert_eq!(cleared, routine);
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::ClearedReviews {
            request: id,
            cleared: 298,
            replayed: false,
        })
    ));
    assert!(view.review.filter.is_none(), "every Routine's cards again");
    assert!(view.review.confirm.is_none());
    let Command::RoutineReview {
        command:
            wire::Command::Enable {
                routine: paused,
                revision: 3,
                enabled: false,
                ..
            },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("the Routine is paused")
    };
    assert_eq!(paused, routine);
}

/// Clear all counts every Routine's results, through the newest of them,
/// and leaves the questions a run waits on, saying so.
#[test]
fn clear_all_leaves_the_questions_and_says_so() {
    let (mut view, commands, _) = surface();
    let first = item();
    let mut paused = share(Uuid::new_v4(), "Mentions", 1, 0, 70);
    paused.enabled = false;
    queued(
        &mut view,
        &first,
        5,
        vec![share(first.routine, "Pricing", 3, 1, 40), paused],
    );
    let _ = commands.try_iter().count();
    assert!(view.review_action(Part::Count));
    assert!(view.review_action(Part::ClearAll));
    assert!(!view.review.menu);
    let (_, words) = view.review_words();
    assert!(words.contains("Clear all 4 cards?"), "{words}");
    assert!(words.contains("1 question stays"), "{words}");
    let actions: Vec<_> = view
        .review_actions()
        .into_iter()
        .map(|(part, _, _)| part)
        .collect();
    assert_eq!(
        actions,
        vec![Part::ConfirmClear, Part::CancelClear],
        "pausing is for one Routine"
    );
    assert!(view.review_action(Part::ConfirmClear));
    let Command::RoutineReview {
        command:
            wire::Command::ClearReviews {
                routine: None,
                through_ms: Some(70),
                ..
            },
        ..
    } = commands.try_recv().unwrap()
    else {
        panic!("every Routine's results are cleared through the newest")
    };
}

#[test]
fn remember_clear_in_chat_keeps_the_review_boundary_and_preserves_pause_confirmation() {
    let (mut view, commands, _) = surface();
    let profile = Uuid::new_v4();
    view.set_review_profile(Some(profile));
    let first = item();
    queued(
        &mut view,
        &first,
        2,
        vec![share(first.routine, "News", 1, 1, 44)],
    );
    let _ = commands.try_iter().count();
    view.review.filter = Some(first.routine);
    assert!(view.review_action(Part::ClearThese));
    assert!(view.review_action(Part::RememberClear));
    assert!(view.review_action(Part::CancelClear));
    assert!(!skips_result_clear_confirmation(profile));
    assert!(view.review_action(Part::ClearThese));
    assert!(!view.review.remember_clear);
    assert!(view.review_action(Part::RememberClear));
    assert!(view.review_action(Part::ConfirmClear));
    assert!(skips_result_clear_confirmation(profile));
    assert!(
        matches!(commands.try_recv(), Ok(Command::RoutineReview { command: wire::Command::ClearReviews { routine: Some(id), through_ms: Some(44), .. }, .. }) if id == first.routine)
    );

    let (mut other, commands, _) = surface();
    other.set_review_profile(Some(profile));
    queued(
        &mut other,
        &first,
        2,
        vec![share(first.routine, "News", 1, 1, 44)],
    );
    let _ = commands.try_iter().count();
    other.review.filter = Some(first.routine);
    assert!(other.review_parts().contains(&Part::AskPause));
    assert!(other.review_action(Part::AskPause));
    assert!(commands.try_recv().is_err());
    assert!(other.review_action(Part::CancelClear));
    assert!(other.review_action(Part::ClearThese));
    assert!(other.review.confirm.is_none());
    assert!(
        matches!(commands.try_recv(), Ok(Command::RoutineReview { command: wire::Command::ClearReviews { routine: Some(id), through_ms: Some(44), .. }, .. }) if id == first.routine)
    );
}

/// Escape lets the menu go first, then the confirmation, then the card.
#[test]
fn escape_closes_the_menu_then_the_confirmation_then_the_card() {
    let (mut view, commands, _) = surface();
    let first = item();
    queued(
        &mut view,
        &first,
        3,
        vec![share(first.routine, "Pricing", 3, 0, 40)],
    );
    let _ = commands.try_iter().count();
    let escape = Key::Named(NamedKey::Escape);
    assert!(view.review_action(Part::Count));
    assert_eq!(
        view.review_key(&escape, None, ModifiersState::empty()),
        Some(true)
    );
    assert!(!view.review.menu && view.review.open);
    assert!(view.review_action(Part::Count));
    assert!(view.review_action(Part::ClearAll));
    assert_eq!(
        view.review_key(&escape, None, ModifiersState::empty()),
        Some(true)
    );
    assert!(view.review.confirm.is_none() && view.review.open);
    assert_eq!(
        view.review_key(&escape, None, ModifiersState::empty()),
        Some(true)
    );
    assert!(!view.review.open);
    assert!(commands.try_recv().is_err(), "nothing was cleared");
}

/// **The menu is the card where it lies** (Steven, 2026-11-24: "hovering
/// over the entries shows the text cursor and clicking on them is not
/// reliable"; "It can go out of the viewport"). Every row takes its press
/// — over the card's words too, which would otherwise start a selection —
/// the pointer is the arrow on it, and it stays inside the window.
#[test]
fn every_menu_row_takes_its_press_and_the_menu_stays_in_the_window() {
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    let first = item();
    let shares: Vec<_> = (0..8)
        .map(|i| share(Uuid::new_v4(), &format!("Test card {i}"), 10, 0, 50))
        .collect();
    for height in [900.0, 520.0] {
        // Choosing a row reads that Routine's cards: start from the whole
        // queue again for each window.
        queued(&mut view, &first, 80, shares.clone());
        view.review.selected = Some(wire::ReviewDetail {
            text: "Rates held steady this morning, and the long words of a result \
                   run on under where the menu opens."
                .into(),
            ..detail(bot, &first)
        });
        view.review.filter = None;
        view.review.menu = false;
        let _ = commands.try_iter().count();
        view.viewport = Rect::new(0.0, 0.0, 420.0, height);
        view.composer_hit_rect = Rect::new(12.0, height - 100.0, 396.0, 80.0);
        view.draw_review(&mut Scene::new(), Affine::IDENTITY);
        assert!(view.review_action(Part::Count));
        view.draw_review(&mut Scene::new(), Affine::IDENTITY);
        let menu = view.review_menu_at().expect("drawn");
        assert!(
            menu.y >= view.viewport.y && menu.y + menu.h <= view.viewport.y + view.viewport.h,
            "inside a window {height} tall: {menu:?}"
        );
        // Every row is the card's, with the arrow over it.
        let rows: Vec<_> = view
            .review
            .targets
            .iter()
            .filter(|(part, _, _)| matches!(part, Part::Show(_)))
            .map(|(part, rect, _)| (*part, *rect))
            .collect();
        assert_eq!(rows.len(), 9, "every Routine and All routines");
        for (_, rect) in &rows {
            let (x, y) = (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
            assert!(view.review_covers(x, y));
            view.pointer = (x, y);
            assert_eq!(view.cursor_icon(), CursorIcon::Default);
        }
        // The last row, wherever it lies, takes the press.
        let (part, rect) = *rows.last().unwrap();
        assert_eq!(part, Part::Show(8));
        assert_eq!(
            view.review_press(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
            Some(true)
        );
        assert!(!view.review.menu, "chosen");
        assert_eq!(view.review.filter, Some(shares[7].routine));
        assert!(view.review.selection.is_none(), "no selection started");
        view.review.pending = None;
        let _ = commands.try_iter().count();
    }
}

/// **A link in the card opens** (2026-11-24: "Make URLs in the card
/// clickable"): a press and release on it follows it, as a reply's link is
/// followed; a drag from it selects instead, and opens nothing.
#[test]
fn a_link_in_the_card_opens_and_a_drag_from_it_selects() {
    let url = "https://example.com/status/2125";
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(wire::ReviewDetail {
        text: format!("{url} Reply: the bracketed line answers it."),
        ..detail(bot, &item())
    });
    view.viewport = Rect::new(0.0, 0.0, 420.0, 700.0);
    view.composer_hit_rect = Rect::new(12.0, 600.0, 396.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let at = view.review.words_at.unwrap();
    let on = (at.x + 4.0, at.y + 6.0);
    assert_eq!(view.review_link_at(on.0, on.1).as_deref(), Some(url));
    crate::tests::OPENED.with(|opened| opened.borrow_mut().clear());

    assert_eq!(view.review_press(on.0, on.1), Some(true));
    assert!(view.review_release());
    crate::tests::OPENED.with(|opened| assert_eq!(*opened.borrow(), vec![url.to_owned()]));

    crate::tests::OPENED.with(|opened| opened.borrow_mut().clear());
    assert_eq!(view.review_press(on.0, on.1), Some(true));
    assert!(view.review_pointer(on, on.0 + 120.0, on.1));
    assert!(view.review_release());
    assert!(view.review_selected_text().is_some(), "a drag selects");
    crate::tests::OPENED.with(|opened| assert!(opened.borrow().is_empty(), "and opens nothing"));
}

/// **A Markdown link in the middle of a line opens too** (Steven,
/// 2026-11-25: "Allow me to click the links"), as a Bot writes them: a
/// list item whose link follows bold words, a second link later on.
#[test]
fn a_markdown_link_inside_a_list_item_opens() {
    let first = "https://x.com/ClaudeDevs/status/1";
    let second = "https://x.com/levelsio/status/2";
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(wire::ReviewDetail {
        text: format!(
            "Five post ideas from the last 24 hours.\n\n\
             1. Mini-thread: \"Claude kills desktop apps\"\n\n\
             - **Source:** [ClaudeDevs: install Claude artifacts as desktop apps]({first}) (62.9K likes).\n\
             - **Reactions:** (3.2K likes) and [levelsio's \"I told you\"]({second}) (2.4K likes)."
        ),
        ..detail(bot, &item())
    });
    view.viewport = Rect::new(0.0, 0.0, 760.0, 900.0);
    view.composer_hit_rect = Rect::new(12.0, 800.0, 736.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let at = view.review.words_at.unwrap();
    let body = view.review.body.unwrap();
    let mut found = Vec::new();
    let mut y = body.y + 1.0;
    while y < body.y + body.h {
        let mut x = at.x + 1.0;
        while x < at.x + at.w {
            if let Some(url) = view.review_link_at(x, y)
                && !found.iter().any(|(u, _): &(String, (f32, f32))| *u == url)
            {
                found.push((url, (x, y)));
            }
            x += 3.0;
        }
        y += 2.0;
    }
    let urls: Vec<&str> = found.iter().map(|(u, _)| u.as_str()).collect();
    assert_eq!(
        urls,
        vec![first, second],
        "both links are under the pointer"
    );
    for (url, (x, y)) in &found {
        crate::tests::OPENED.with(|opened| opened.borrow_mut().clear());
        assert_eq!(view.review_press(*x, *y), Some(true));
        // A hand moves a little between press and release: still a click.
        view.review_pointer((*x, *y), *x + 2.0, *y + 1.0);
        assert!(view.review_release());
        crate::tests::OPENED.with(|opened| assert_eq!(*opened.borrow(), vec![url.clone()]));
        assert!(view.review_selected_text().is_none(), "and selects nothing");
    }
}

/// **A reply moves the card on** (Steven, 2026-11-25: "When I type a
/// message and press enter don't close the card if there are more"): the
/// reply the Bot accepted settled its result, so the next one waiting takes
/// the card; after the last the card shuts.
#[test]
fn a_reply_to_a_card_moves_it_on_to_the_next_and_shuts_after_the_last() {
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let (first, second) = (item(), item());
    view.review.items = vec![first.clone(), second.clone()];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    let replied = view.attached_review().unwrap();
    while commands.try_recv().is_ok() {}

    view.accepted_review_context(&replied);
    assert!(view.review.open, "one more is waiting");
    assert_eq!(view.review.count, 1);
    assert_eq!(
        view.review
            .items
            .iter()
            .map(|i| i.occurrence)
            .collect::<Vec<_>>(),
        vec![second.occurrence]
    );
    assert!(
        commands.try_iter().any(|c| matches!(c,
            Command::RoutineReview { command: wire::Command::Review { occurrence, .. }, .. }
                if occurrence == second.occurrence)),
        "the next result is read for the card"
    );

    view.review.pending = None;
    view.review.selected = Some(detail(bot, &second));
    let replied = view.attached_review().unwrap();
    view.accepted_review_context(&replied);
    assert!(!view.review.open, "none is left: the card shuts");
    assert!(view.attached_review().is_none());
}

/// **The card's top edge grows it** (Steven, 2026-11-25: "Allow me to grow
/// the card vertically"): dragged up the card is taller, up to the room
/// above the composer, and stays that tall for the next card.
#[test]
#[ignore = "the review is a page, with no edge to drag (PAGE, 2026-12-02)"]
fn dragging_the_cards_top_edge_grows_it_up_to_the_room_above_the_composer() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    let long = (0..80)
        .map(|i| format!("Line {i} of a long result."))
        .collect::<Vec<_>>()
        .join("\n\n");
    view.review.selected = Some(wire::ReviewDetail {
        text: long,
        ..detail(bot, &item())
    });
    view.viewport = Rect::new(0.0, 0.0, 760.0, 900.0);
    view.composer_hit_rect = Rect::new(12.0, 800.0, 736.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let before = view.review.panel.unwrap();
    assert!(
        (before.h - MAX_PANEL_H).abs() < 0.5,
        "a long result starts at the usual cap"
    );
    assert!(view.review_grip_at(before.x + 50.0, before.y));
    assert!(!view.review_grip_at(before.x + 50.0, before.y + 30.0));

    assert_eq!(view.review_press(before.x + 50.0, before.y), Some(true));
    assert!(view.review_pointer(
        (before.x + 50.0, before.y),
        before.x + 50.0,
        before.y - 200.0
    ));
    assert!(view.review_release());
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let grown = view.review.panel.unwrap();
    assert!(
        (grown.h - (before.h + 200.0)).abs() < 0.5,
        "{} grew by the drag",
        grown.h
    );
    assert!(
        (grown.y + grown.h - (before.y + before.h)).abs() < 0.5,
        "its bottom stays over the composer"
    );

    // **Another chat's card opens as tall** (Steven, 2026-11-25: "Remember
    // the last high position"): leaving the chat, or another Bot's chat,
    // keeps it.
    let (mut other, _, _) = surface();
    let (bot, _, _) = other.review_subject().unwrap();
    other.review.pending = None;
    other.review.open = true;
    other.review.selected = Some(wire::ReviewDetail {
        text: (0..80)
            .map(|i| format!("Line {i} of a long result."))
            .collect::<Vec<_>>()
            .join("\n\n"),
        ..detail(bot, &item())
    });
    other.viewport = view.viewport;
    other.composer_hit_rect = view.composer_hit_rect;
    other.draw_review(&mut Scene::new(), Affine::IDENTITY);
    assert!(
        (other.review.panel.unwrap().h - grown.h).abs() < 0.5,
        "another chat's card opens at the dragged height"
    );

    // Never past the room above the composer.
    assert_eq!(view.review_press(grown.x + 50.0, grown.y), Some(true));
    view.review_pointer((grown.x + 50.0, grown.y), grown.x + 50.0, -5000.0);
    view.review_release();
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let tallest = view.review.panel.unwrap();
    assert!(tallest.y >= view.viewport.y, "inside the window");
    assert!((tallest.h - view.review.room).abs() < 0.5);
}

/// **The full view** (Steven, 2026-11-25: "We need a full view expand
/// mode"): the card's *Full view* button gives it the conversation's whole
/// height above the composer, side to side; the result stays in the
/// composer's reading column; the arrows move to its sides and step; Escape
/// brings the card back before it closes it.
#[test]
#[ignore = "the card offers no full view for now (FULL_VIEW, 2026-11-30)"]
fn the_full_view_takes_the_conversation_and_escape_brings_the_card_back() {
    let (mut view, commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let (first, second) = (item(), item());
    view.review.items = vec![first.clone(), second.clone()];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    view.viewport = Rect::new(0.0, 0.0, 1100.0, 720.0);
    view.composer_hit_rect = Rect::new(240.0, 640.0, 640.0, 60.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let target = |view: &ChatSurface, part: Part| {
        view.review
            .targets
            .iter()
            .find(|(p, _, _)| *p == part)
            .map(|(_, rect, _)| *rect)
    };
    let centre = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let expand = target(&view, Part::Expand).expect("the card offers its full view");
    assert!(
        target(&view, Part::Previous).is_some(),
        "the card keeps its arrows"
    );
    let (x, y) = centre(expand);
    assert_eq!(view.review_press(x, y), Some(true));
    assert!(view.review.full);

    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let panel = view.review.panel.unwrap();
    assert_eq!(
        (panel.x, panel.y, panel.w),
        (0.0, 0.0, 1100.0),
        "side to side, from the top"
    );
    assert!(
        panel.y + panel.h <= 640.0 && panel.y + panel.h > 600.0,
        "down to the composer"
    );
    let words = view.review.words_at.unwrap();
    assert!(
        words.x >= 240.0 && words.x + words.w <= 880.0,
        "in the reading column"
    );
    assert!(target(&view, Part::Collapse).is_some(), "the way back");
    assert!(target(&view, Part::Expand).is_none());
    let sides: Vec<_> = view
        .review
        .sides
        .iter()
        .map(|(p, r, on)| (*p, *r, *on))
        .collect();
    assert_eq!(
        sides.iter().map(|(p, _, _)| *p).collect::<Vec<_>>(),
        vec![Part::Previous, Part::Next]
    );
    assert!(
        sides[0].1.x + sides[0].1.w < 240.0 && sides[1].1.x > 880.0,
        "at the sides"
    );
    assert!(!sides[0].2 && sides[1].2, "the first has none before it");

    // A press beside the result is the full view's, not the conversation's.
    assert_eq!(view.review_press(120.0, 200.0), Some(true));
    assert!(view.review_covers(120.0, 200.0));

    while commands.try_recv().is_ok() {}
    let (x, y) = centre(sides[1].1);
    assert_eq!(view.review_press(x, y), Some(true));
    assert!(
        commands.try_iter().any(|c| matches!(c,
            Command::RoutineReview { command: wire::Command::Review { occurrence, .. }, .. }
                if occurrence == second.occurrence)),
        "the side arrow steps to the next result"
    );

    view.review.pending = None;
    assert_eq!(
        view.review_key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()),
        Some(true)
    );
    assert!(!view.review.full, "Escape leaves the full view");
    assert!(view.review.open, "and keeps the card");
    assert_eq!(
        view.review_key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()),
        Some(true)
    );
    assert!(!view.review.open, "then closes it");
}

/// **OK is the card's primary action, and copy and save are buttons**
/// (2026-11-25, from the design: "notice the copy and save icons"): the
/// footer's icons are the action's height, square, beside OK.
#[test]
fn the_footer_tools_are_square_buttons_at_the_actions_height() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let first = item();
    view.review.items = vec![first.clone()];
    view.review.count = 1;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    view.viewport = Rect::new(0.0, 0.0, 900.0, 700.0);
    view.composer_hit_rect = Rect::new(100.0, 600.0, 700.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let rect = |part: Part| {
        view.review
            .targets
            .iter()
            .find(|(p, _, _)| *p == part)
            .map(|(_, r, _)| *r)
            .unwrap()
    };
    let (ok, copy, save) = (rect(Part::Ok), rect(Part::Copy), rect(Part::Save));
    assert!((copy.h - ok.h).abs() < 0.5 && (copy.w - copy.h).abs() < 0.5);
    assert!((save.h - ok.h).abs() < 0.5 && (save.w - save.h).abs() < 0.5);
    assert!(
        view.review_actions()
            .iter()
            .any(|(part, _, primary)| *part == Part::Ok && *primary),
        "OK is primary"
    );
}

/// **Enter with nothing to say is OK** (Steven, 2026-11-25): an empty
/// composer's Enter settles the result as handled; with words, Enter sends
/// them as ever. OK wears the Enter key.
#[test]
fn enter_in_an_empty_composer_is_ok() {
    let (mut view, _, _) = surface();
    idle(&mut view);
    let (bot, _, _) = view.review_subject().unwrap();
    let result = item();
    view.review.pending = None;
    view.restore_review_context(Some(Attachment {
        detail: detail(bot, &result),
        token: Uuid::new_v4(),
    }));
    view.focus = Focus::Composer;
    view.composer.set_text("a thought");
    let enter = Key::Named(NamedKey::Enter);
    assert_eq!(
        view.review_key(&enter, None, ModifiersState::empty()),
        None,
        "words go to the composer's own Enter"
    );
    view.composer.set_text("");
    assert_eq!(
        view.review_key(&enter, None, ModifiersState::empty()),
        Some(true)
    );
    assert!(matches!(
        view.review.pending.as_ref().map(|(_, c)| c),
        Some(wire::Command::SkipReview { done: true, occurrence, .. }) if *occurrence == result.occurrence
    ));
}

/// **The result's line** (Steven, 2026-11-25: "Show the next run and add an
/// option to edit"): when its Routine runs next, and *Edit*, which asks the
/// window for the Routine's instructions.
#[test]
fn the_result_line_says_the_next_run_and_edit_opens_the_routine() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let first = item();
    view.review.items = vec![first.clone()];
    view.review.count = 1;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let mut waiting = share(first.routine, &first.name, 1, 0, 0);
    waiting.next_due_ms = Some(now + 3 * 3_600_000 + 60_000);
    view.review.routines = vec![waiting];
    let (meta, _) = view.review_words();
    assert!(!meta.contains("Next"), "the line's end says it: {meta}");
    assert_eq!(view.review_next_run().as_deref(), Some("Next: in 3h"));

    view.viewport = Rect::new(0.0, 0.0, 900.0, 700.0);
    view.composer_hit_rect = Rect::new(100.0, 600.0, 700.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let edit = view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::EditRoutine)
        .map(|(_, at, _)| *at)
        .expect("Edit sits beside the title");
    let metrics = view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::RoutineMetrics)
        .map(|(_, at, _)| *at)
        .expect("Metrics is on the same line");
    assert!(metrics.x + metrics.w <= edit.x);
    assert_eq!(
        view.review_press(metrics.x + metrics.w / 2.0, metrics.y + metrics.h / 2.0),
        Some(true)
    );
    assert_eq!(view.take_routine_metrics_request(), Some(first.routine));
    assert_eq!(view.take_routine_metrics_request(), None);
    let words = view.review.words_at.unwrap();
    assert!(
        edit.x + edit.w < words.x + words.w - 8.0,
        "the icons stay beside the short title"
    );
    assert_eq!(
        view.review_press(edit.x + edit.w / 2.0, edit.y + edit.h / 2.0),
        Some(true)
    );
    assert_eq!(
        view.take_routine_edit_request(),
        Some((bot.as_uuid(), first.routine, first.name.clone()))
    );
    assert_eq!(view.take_routine_edit_request(), None, "taken once");
}

/// **Back to a card OK'd too soon** (Steven, 2026-11-25: "I messed up and
/// pressed enter without fully going over a card ... allow me to go back"):
/// OK settles the card and the count drops, but *Previous* shows it again
/// while the card is open. **There is no last card** (Steven, 2026-11-27:
/// "Let's remove the last screen"): once nothing waits, the card shuts and
/// forgets what it settled.
#[test]
fn ok_moves_on_previous_goes_back_and_the_card_shuts_when_nothing_waits() {
    let (mut view, commands, _) = surface();
    let (bot, thread, _) = view.review_subject().unwrap();
    view.review.pending = None;
    let (first, second) = (item(), item());
    view.review.items = vec![first.clone(), second.clone()];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &first));
    assert!(!view.review_can_step(false), "nothing settled yet");

    // OK, as the server answers it, and the refresh after it.
    let ok = |view: &mut ChatSurface, settled: &wire::ReviewItem, left: Vec<wire::ReviewItem>| {
        assert!(view.review_action(Part::Ok));
        let Command::RoutineReview {
            request,
            command: wire::Command::SkipReview { id, .. },
            ..
        } = commands.try_recv().unwrap()
        else {
            panic!()
        };
        let mut handled = settled.clone();
        handled.review = Some("handled".into());
        assert!(view.review_response(
            thread,
            request,
            Ok(wire::Response::SkippedReview {
                request: id,
                item: handled,
                replayed: false,
            })
        ));
        let _ = view.take_activity();
        let Command::RoutineReview {
            request,
            command: wire::Command::Reviews { before: None, .. },
            ..
        } = commands.try_recv().unwrap()
        else {
            panic!()
        };
        assert!(view.review_response(
            thread,
            request,
            Ok(wire::Response::Reviews {
                page: wire::ReviewPage {
                    bot: bot.as_uuid(),
                    count: left.len() as u64,
                    items: left,
                    next: None,
                    routines: vec![],
                }
            })
        ));
    };
    // The next card, as its read answers.
    let shown = |view: &mut ChatSurface, item: &wire::ReviewItem| {
        while commands.try_recv().is_ok() {}
        view.review.pending = None;
        view.review.selected = Some(detail(bot, item));
        view.review.shown = view.review.selected.clone();
    };

    ok(&mut view, &first, vec![second.clone()]);
    assert!(view.review.open, "one more waits");
    shown(&mut view, &second);

    // Back: the card as it was, no longer waiting.
    assert!(view.review_action(Part::Previous));
    let back = view.review_displayed().unwrap();
    assert_eq!(back.item.occurrence, first.occurrence);
    assert_eq!(back.item.review.as_deref(), Some("handled"));
    assert!(
        !view
            .review_actions()
            .iter()
            .any(|(part, _, _)| matches!(part, Part::Ok | Part::Skip)),
        "a settled card is not settled again"
    );
    assert!(commands.try_recv().is_err(), "going back asks for nothing");

    // On again, by Enter in an empty composer: the one still waiting.
    view.focus = Focus::Composer;
    let enter = Key::Named(NamedKey::Enter);
    assert_eq!(
        view.review_key(&enter, None, ModifiersState::empty()),
        Some(true)
    );
    shown(&mut view, &second);
    assert_eq!(
        view.review_displayed().map(|d| d.item.occurrence),
        Some(second.occurrence)
    );

    // Its OK leaves nothing waiting: the card shuts, with no last screen.
    ok(&mut view, &second, vec![]);
    assert!(!view.review.open, "nothing waits: the card shuts");
    assert!(view.review.done.is_empty(), "what it settled goes with it");
    assert_eq!(view.review_label(), None, "nothing counts any more");
    assert!(view.review_send_ready());
}

#[test]
fn routine_picker_leaves_room_for_its_shadow_and_aligns_compact_targets() {
    let (mut view, _commands, _) = surface();
    let first = item();
    queued(
        &mut view,
        &first,
        3,
        vec![share(first.routine, "Ask me a random question", 3, 0, 40)],
    );
    for width in [270., 334., 900.] {
        view.viewport = Rect::new(60., 0., width, 600.);
        view.composer_hit_rect = Rect::new(72., 500., width - 24., 80.);
        view.draw_review(&mut Scene::new(), Affine::IDENTITY);
        assert!(view.review_action(Part::Count));
        view.draw_review(&mut Scene::new(), Affine::IDENTITY);
        let menu = view.review_menu_at().unwrap();
        assert!(menu.x >= view.viewport.x + 16.);
        assert!(menu.x + menu.w <= view.viewport.x + width - 16.);
        assert!(menu.w <= 248. && menu.h <= 110., "{menu:?}");
        for part in [Part::Show(0), Part::Show(1), Part::ClearAll] {
            let (_, row, _) = view
                .review
                .targets
                .iter()
                .find(|(p, _, _)| *p == part)
                .unwrap();
            assert_eq!(row.h, 30.);
            assert_eq!(row.x - menu.x, 6.);
            assert_eq!(row.w, menu.w - 12.);
        }
        view.dismiss_review_menu();
    }
}

/// **The menu widens to its longest Routine name** (Steven, 2026-11-26:
/// "Design doesn't look good" — names ran into their counts): as wide as
/// the longest row, from its narrowest up to its widest; past that the
/// name gives way, never its count.
#[test]
fn the_show_menu_widens_to_its_longest_name_up_to_a_limit() {
    let (mut view, _commands, _) = surface();
    let first = item();
    let wide = |view: &mut ChatSurface, names: &[&str]| {
        let shares: Vec<_> = names
            .iter()
            .map(|name| share(Uuid::new_v4(), name, 7, 0, 50))
            .collect();
        queued(view, &first, 30, shares);
        let (_, thread, _) = view.review_subject().unwrap();
        let menu = view.review_menu(thread.as_uuid());
        menu.width(&mut view.engine, 900.0)
    };
    assert_eq!(wide(&mut view, &["Short"]), controls::MENU_W);
    let medium = wide(
        &mut view,
        &["Market scout: agent-first services (Koru Weave)"],
    );
    assert!(
        medium > controls::MENU_W && medium < controls::MENU_MAX_W,
        "{medium}"
    );
    let long = wide(
        &mut view,
        &["Market scout: a name far longer than any menu should ever grow to fit"],
    );
    assert_eq!(long, controls::MENU_MAX_W);
    // Never wider than the room it has.
    let (_, thread, _) = view.review_subject().unwrap();
    let menu = view.review_menu(thread.as_uuid());
    assert_eq!(menu.width(&mut view.engine, 280.0), 280.0);
}

/// **Every press target on the card is the arrow** (Steven, 2026-11-27:
/// "hover on ok shows the text cursor. same goes for the dropdown
/// chevron"): its buttons and its count, never the I-beam of the words or
/// the composer around them.
#[test]
fn every_card_button_shows_the_arrow() {
    let (mut view, _commands, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    let first = item();
    let shares = vec![share(Uuid::new_v4(), "Morning reading", 10, 0, 50)];
    queued(&mut view, &first, 15, shares);
    view.review.selected = Some(wire::ReviewDetail {
        text: "Rates held steady this morning.".into(),
        ..detail(bot, &first)
    });
    view.viewport = Rect::new(0.0, 0.0, 420.0, 700.0);
    view.composer_hit_rect = Rect::new(12.0, 600.0, 396.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let targets = view.review.targets.clone();
    assert!(targets.iter().any(|(part, _, _)| *part == Part::Ok));
    assert!(targets.iter().any(|(part, _, _)| *part == Part::Count));
    let mut wrong = vec![];
    for (part, rect, _) in targets {
        for (x, y) in [
            (rect.x + rect.w * 0.5, rect.y + rect.h * 0.5),
            (rect.x + 2.0, rect.y + 2.0),
            (rect.x + rect.w - 2.0, rect.y + rect.h - 2.0),
        ] {
            view.pointer = (x, y);
            // The card answers for the point itself, ahead of the reply
            // it lies over, whose words would give the I-beam.
            if view.review_cursor(x, y) != Some(CursorIcon::Default)
                || view.cursor_icon() != CursorIcon::Default
            {
                wrong.push((part, x, y, view.cursor_icon()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    // Its words keep the I-beam.
    let words = view.review.words_at.unwrap();
    let (x, y) = (words.x + 4.0, words.y + 6.0);
    assert_eq!(view.review_cursor(x, y), Some(CursorIcon::Text));
}

/// **A saved height comes back, and never overflows** (Steven, 2026-11-27:
/// "Remember the height of the card the user selected but be careful when
/// restoring so we don't overflow"): the window gives back the height
/// chosen last time; in a shorter window the card is cut to the room above
/// the composer, and the chosen height is not lowered to it, so a taller
/// window shows it again. A value no drag could make changes nothing.
#[test]
#[ignore = "the review is a page, with no edge to drag (PAGE, 2026-12-02)"]
fn a_saved_card_height_comes_back_cut_to_the_room_it_has() {
    let (mut view, _, _) = surface();
    let (bot, _, _) = view.review_subject().unwrap();
    view.review.pending = None;
    view.review.open = true;
    view.review.selected = Some(wire::ReviewDetail {
        text: (0..120)
            .map(|i| format!("Line {i} of a long result."))
            .collect::<Vec<_>>()
            .join("\n\n"),
        ..detail(bot, &item())
    });
    crate::set_routine_card_height(Some(700.0));
    assert_eq!(crate::routine_card_height(), Some(700.0));

    // A tall window: the card stands as tall as chosen.
    view.viewport = Rect::new(0.0, 0.0, 760.0, 1000.0);
    view.composer_hit_rect = Rect::new(12.0, 900.0, 736.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let tall = view.review.panel.unwrap();
    assert!((tall.h - 700.0).abs() < 0.5, "{}", tall.h);

    // A short one: inside the window, over the composer, the choice kept.
    view.viewport = Rect::new(0.0, 0.0, 760.0, 520.0);
    view.composer_hit_rect = Rect::new(12.0, 420.0, 736.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let short = view.review.panel.unwrap();
    assert!(short.y >= view.viewport.y, "inside the window: {short:?}");
    assert!(
        short.y + short.h <= view.composer_hit_rect.y,
        "over the composer"
    );
    assert!((short.h - view.review.room).abs() < 0.5);
    assert_eq!(crate::routine_card_height(), Some(700.0), "kept as chosen");

    // Tall again: as chosen.
    view.viewport = Rect::new(0.0, 0.0, 760.0, 1000.0);
    view.composer_hit_rect = Rect::new(12.0, 900.0, 736.0, 80.0);
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    assert!((view.review.panel.unwrap().h - 700.0).abs() < 0.5);

    // Damaged values change nothing.
    for bad in [f32::NAN, f32::INFINITY, 3.0, -50.0] {
        crate::set_routine_card_height(Some(bad));
        assert_eq!(crate::routine_card_height(), Some(700.0), "{bad}");
    }
}

/// **The first Enter after opening is Done** (Steven, 2026-12-03: "The
/// first enter is not working … it closes the card and doesn't switch to
/// next"): opening the review from its pill leaves the keyboard in the
/// composer, where Done wears the Enter key. It used to land on the
/// review's controls with *Back to chat* under it, so Enter closed it.
#[test]
fn the_first_enter_after_opening_from_the_pill_is_done() {
    let (mut view, _commands, _) = surface();
    idle(&mut view);
    let first = item();
    queued(&mut view, &first, 2, vec![]);
    view.review.open = false;
    view.focus = Focus::Composer;
    view.composer_rect();
    let pill = view
        .composer_shell
        .as_ref()
        .and_then(|s| s.review())
        .expect("the pill is drawn");
    assert_eq!(
        view.review_press(pill.x + pill.w / 2.0, pill.y + pill.h / 2.0),
        Some(true)
    );
    assert!(view.review.open, "the pill opens the review");
    assert_eq!(view.focus, Focus::Composer, "typing goes to the reply");

    let enter = Key::Named(NamedKey::Enter);
    assert_eq!(
        view.review_key(&enter, None, ModifiersState::empty()),
        Some(true)
    );
    assert!(view.review.open, "Enter does not close the review");
    assert!(matches!(
        view.review.pending.as_ref().map(|(_, c)| c),
        Some(wire::Command::SkipReview { done: true, occurrence, .. }) if *occurrence == first.occurrence
    ));
}

/// **A press outside the permission list shuts it over the review page**
/// (Steven, 2026-12-03: "close when in the card mode if I click outside
/// the popover"): the page took every press over itself first, so the
/// list never heard of one beside it.
#[test]
fn a_press_on_the_review_page_shuts_the_permission_list() {
    let (mut view, _commands, _) = surface();
    idle(&mut view);
    let first = item();
    queued(&mut view, &first, 2, vec![]);
    let provider = view
        .transcript
        .as_ref()
        .expect("a Bot's chat")
        .chat
        .current_model
        .provider
        .clone();
    let mode = |id: &str, name: &str| koru_ai_wire::AgentModeView {
        id: id.into(),
        name: Some(name.into()),
        description: None,
    };
    view.agent_modes.insert(
        provider,
        crate::approval_modes::ListedModes {
            modes: vec![
                mode("default", "Manual"),
                mode("acceptEdits", "Accept edits"),
            ],
            default: Some("default".into()),
        },
    );
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 700.0);
    view.composer_rect();
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let chip = view
        .approval_mode_button()
        .expect("a Bot's chat exposes approval modes on send");
    assert!(view.context_menu(chip.x + 2.0, chip.y + 2.0));
    let panel = view.approval_mode_panel().expect("the list is open");

    // Beside the list, on the review page's words.
    let words = view.review.body.expect("the page is drawn");
    let (x, y) = (words.x + 8.0, words.y + 8.0);
    assert!(!panel.contains(x, y));
    view.mouse_down(x, y);
    assert!(view.approval_mode_panel().is_none(), "the press shuts it");
    assert!(view.review.open, "and the page stays");

    // A row is the list's, before the page is asked.
    assert!(view.context_menu(chip.x + 2.0, chip.y + 2.0));
    let row = view.approval_mode_row_rect(1).expect("a second row");
    view.mouse_down(row.x + 20.0, row.y + 10.0);
    assert!(
        view.approval_mode_panel().is_none(),
        "chosen, the list shuts"
    );
}

/// Clicking a link, text, blank card surface, or dismissing the `1 of N` menu
/// activates the card with Enter ready for Done (never stuck on `Part::Count`
/// re-opening the Show dropdown).
#[test]
fn clicking_anywhere_on_review_card_or_link_keeps_enter_bound_to_done() {
    let (mut view, _commands, _) = surface();
    idle(&mut view);
    let (bot, _, _) = view.review_subject().unwrap();
    let first = item();
    queued(
        &mut view,
        &first,
        3,
        vec![share(first.routine, "Showcase watch", 3, 0, 40)],
    );
    view.review.selected = Some(wire::ReviewDetail {
        text: "See https://example.com/post for details.".into(),
        ..detail(bot, &first)
    });
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 700.0);
    view.composer_rect();
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);

    // 1. Open the `1 of 3` menu via click: focus is on review controls while open.
    let count = view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::Count)
        .map(|(_, rect, _)| *rect)
        .expect("count target");
    assert_eq!(
        view.review_press(count.x + count.w * 0.5, count.y + count.h * 0.5),
        Some(true)
    );
    assert!(view.review.menu);
    assert_eq!(view.focus, Focus::RoutineReview);

    // 2. Dismiss the menu by clicking the card body: focus returns to composer.
    let body = view.review.body.expect("body rect");
    assert_eq!(view.review_press(body.x + 8.0, body.y + 8.0), Some(true));
    assert!(!view.review.menu);
    assert_eq!(view.focus, Focus::Composer);

    // 3. Even if focus was previously moved to Part::Count (e.g. via keyboard),
    //    clicking a link or clicking anywhere on the card restores Enter -> Done.
    view.focus = Focus::RoutineReview;
    view.review.cursor = Part::Count;
    let words = view.review.words_at.expect("words rect");
    let link_x = words.x + 80.0;
    let link_y = words.y + 8.0;
    assert_eq!(view.review_press(link_x, link_y), Some(true));
    let _ = view.review_release();
    assert_eq!(
        view.focus,
        Focus::Composer,
        "clicking in card words/link returns keyboard focus for Enter -> Done"
    );

    let enter = Key::Named(NamedKey::Enter);
    assert_eq!(
        view.review_key(&enter, None, ModifiersState::empty()),
        Some(true)
    );
    assert!(
        !view.review.menu,
        "Enter must not re-open the Show dropdown modal"
    );
    assert!(matches!(
        view.review.pending.as_ref().map(|(_, c)| c),
        Some(wire::Command::SkipReview { done: true, occurrence, .. }) if *occurrence == first.occurrence
    ));
}

/// Clicking *Clear these N* below the filter opens the confirmation without
/// leaving a duplicate dead *Clear these N* button in the header; confirming
/// clears that Routine, switches back to All mode, loads the next waiting card
/// from the remaining queue, and leaves Enter bound to Done.
#[test]
fn clear_these_click_hides_duplicate_header_button_and_returns_to_all_queue() {
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let (bot, thread, _) = view.review_subject().unwrap();
    let routine_a = Uuid::new_v4();
    let routine_b = Uuid::new_v4();
    let mut a1 = item();
    a1.routine = routine_a;
    a1.name = "Routine A".into();
    let mut b1 = item();
    b1.routine = routine_b;
    b1.name = "Routine B".into();

    // Start filtered on Routine A (2 cards), while Routine B still has 1 card.
    view.review.filter = Some(routine_a);
    view.review.routines = vec![
        share(routine_a, "Routine A", 2, 0, 50),
        share(routine_b, "Routine B", 1, 0, 40),
    ];
    view.review.items = vec![a1.clone()];
    view.review.count = 2;
    view.review.open = true;
    view.review.selected = Some(detail(bot, &a1));
    view.review.shown = view.review.selected.clone();
    view.review.pending = None;
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 700.0);
    view.composer_rect();
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);

    // 1. Clicking the *Clear these 2* button below the filter hits Part::ClearThese.
    let clear_these = view
        .review
        .targets
        .iter()
        .find(|(part, _, enabled)| *part == Part::ClearThese && *enabled)
        .map(|(_, rect, _)| *rect)
        .expect("Clear these button is drawn and enabled in the filter row");
    assert_eq!(
        view.review_press(
            clear_these.x + clear_these.w * 0.5,
            clear_these.y + clear_these.h * 0.5
        ),
        Some(true)
    );
    assert_eq!(view.review.confirm, Some(Some(routine_a)));

    // 2. While confirming, the duplicate header *Clear these 2* button is hidden;
    //    only the confirmation footer button (*ConfirmClear*) is shown.
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    assert!(
        !view
            .review
            .targets
            .iter()
            .any(|(part, _, _)| *part == Part::ClearThese),
        "duplicate Clear these button must not stay visible during confirmation"
    );
    let confirm = view
        .review
        .targets
        .iter()
        .find(|(part, _, enabled)| *part == Part::ConfirmClear && *enabled)
        .map(|(_, rect, _)| *rect)
        .expect("ConfirmClear button is drawn in the confirmation footer");
    while commands.try_recv().is_ok() {}

    // 3. Clicking the confirmation button sends ClearReviews.
    assert_eq!(
        view.review_press(confirm.x + confirm.w * 0.5, confirm.y + confirm.h * 0.5),
        Some(true)
    );
    let Command::RoutineReview {
        request,
        command: wire::Command::ClearReviews { id, routine, .. },
        ..
    } = commands.try_recv().expect("ClearReviews command")
    else {
        panic!("expected ClearReviews");
    };
    assert_eq!(routine, Some(routine_a));

    // 4. ClearedReviews resets to All mode (filter = None), returns focus to
    //    the composer for Enter -> Done, and refreshes the All-routines queue.
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::ClearedReviews {
            request: id,
            cleared: 2,
            replayed: false,
        })
    ));
    assert_eq!(view.review.filter, None, "back to All mode");
    assert_eq!(view.review.confirm, None);
    assert_eq!(view.focus, Focus::Composer, "Enter ready for Done again");

    let Command::RoutineReview {
        request: list_req,
        command: wire::Command::Reviews {
            routine: list_filter,
            ..
        },
        ..
    } = commands.try_recv().expect("All-routines refresh")
    else {
        panic!("expected Reviews refresh");
    };
    assert_eq!(list_filter, None, "refresh requests All routines");

    // 5. All-routines queue arrives with Routine B's card -> opens it right away.
    assert!(view.review_response(
        thread,
        list_req,
        Ok(wire::Response::Reviews {
            page: wire::ReviewPage {
                bot: bot.as_uuid(),
                count: 1,
                routines: vec![share(routine_b, "Routine B", 1, 0, 40)],
                items: vec![b1.clone()],
                next: None,
            },
        })
    ));
    assert!(view.review.open, "card stays open in All-routines queue");
    let Command::RoutineReview {
        command: wire::Command::Review { occurrence, .. },
        ..
    } = commands.try_recv().expect("opens first remaining card")
    else {
        panic!("expected Review load for remaining card");
    };
    assert_eq!(occurrence, b1.occurrence);
}

/// Web links inside Routine review cards match main-chat links: they project
/// OG titles and icon leads, refresh when previews arrive, repaint on hover,
/// open the OpenGraph hover card, keep the arrow cursor over the card, and
/// hide the card on scroll.
#[test]
fn review_card_links_project_previews_hover_and_open_og_card() {
    let url = "https://review-card-og.test/invitation";
    let (mut view, _, _) = surface();
    idle(&mut view);
    let (bot, _, _) = view.review_subject().unwrap();
    let entry = item();
    let mut card = detail(bot, &entry);
    card.text = format!("See [Curator's invitation]({url}) · {url}");

    view.review.items = vec![entry.clone()];
    view.review.count = 1;
    view.review.open = true;
    view.review.selected = Some(card);
    view.review.shown = view.review.selected.clone();
    view.review.pending = None;
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 700.0);
    view.composer_rect();
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);

    // Before the preview arrives, the bare link shows its raw address.
    let before = view.review.words.as_ref().unwrap().text.clone();
    assert!(before.contains(url), "before preview: {before:?}");

    // Once the preview lands, maintain_link_previews invalidates the card
    // words and the next draw projects the title without a missing icon's gap.
    crate::link_preview::insert_for_test(
        url,
        crate::link_preview::Preview {
            title: Some("Curator Showcase".into()),
            description: Some("Annual game showcase details".into()),
            site: "review-card-og.test".into(),
            image: None,
            icon: None,
        },
    );
    assert!(view.maintain_link_previews(std::time::Instant::now()));
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
    let after = view.review.words.as_ref().unwrap().text.clone();
    assert!(
        !after.contains(crate::link_preview::LEAD),
        "an iconless link must start with its label: {after:?}"
    );
    assert!(
        after.contains("Curator Showcase"),
        "bare link in review card must project OG title: {after:?}"
    );

    // Sweep the drawn words to locate the link point.
    let words = view.review.words_at.expect("words rect");
    let mut hit = None;
    let mut y = words.y + 2.0;
    while y < words.y + words.h && hit.is_none() {
        let mut x = words.x + 2.0;
        while x < words.x + words.w {
            if view
                .review_conversation_link_at(x, y)
                .is_some_and(|link| link.url == url)
            {
                hit = Some((x, y));
                break;
            }
            x += 4.0;
        }
        y += 4.0;
    }
    let (lx, ly) = hit.expect("review_conversation_link_at finds the link");

    // Hovering onto the link repaints and arms the OpenGraph link card.
    assert!(view.mouse_move(lx, ly));
    assert!(view.link_card.deadline().is_some());

    // Advance past the tooltip delay and draw the surface: the OpenGraph card
    // appears above the review card and keeps the default arrow cursor.
    let wait = koru_draw::theme::motion::tooltip().hover_delay;
    let later = std::time::Instant::now() + wait + std::time::Duration::from_millis(50);
    assert!(view.link_card.maintain(later));
    assert_eq!(view.link_card.shown_url(later), Some(url));
    let mut scene = Scene::new();
    let page = crate::link_preview::lookup(url).expect("test preview");
    view.link_card.draw(
        &mut scene,
        Affine::IDENTITY,
        &mut view.engine,
        view.viewport,
        (lx, ly),
        later,
        Some(crate::link_card::PagePreview {
            preview: &page,
            has_image: false,
            image: None,
        }),
    );
    let card_rect = view
        .link_card
        .card_rect(later)
        .expect("OG link card drawn over review card");
    assert!(card_rect.w > 0.0 && card_rect.h > 0.0);

    // Scrolling the review card hides the link card so it never floats stale.
    view.pointer = (lx, ly);
    assert!(view.scroll_by(winit::event::MouseScrollDelta::LineDelta(0.0, -1.0)));
    assert_eq!(view.link_card.shown_url(later), None);
}

/// Completing a routine review response clears `waiting` so an idle Bot tab
/// does not leave `ai:poll` waking the event loop at 62.5 Hz forever.
#[test]
fn review_response_clears_waiting_so_idle_bot_stops_polling() {
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let _ = commands.try_iter().count();
    view.review.pending = None;
    view.review.stamp = None;
    view.refresh_reviews();
    let (bot, thread, _) = view.review_subject().unwrap();
    let Command::RoutineReview { request, .. } = commands.try_recv().unwrap() else {
        panic!("review read was queued");
    };
    assert!(view.waiting, "in-flight review read sets waiting");
    assert!(view.review_response(
        thread,
        request,
        Ok(wire::Response::Reviews {
            page: wire::ReviewPage {
                bot: bot.as_uuid(),
                count: 0,
                items: Vec::new(),
                next: None,
                routines: Vec::new(),
            },
        }),
    ));
    assert!(!view.waiting, "completed review read clears waiting");
    assert_ne!(
        view.maintenance_clock().map(|(_, name)| name),
        Some("ai:poll"),
        "idle Bot tab must not stay on the 16 ms ai:poll clock"
    );
}

/// **Right-clicking the composer's unread decision cards pill** opens the same
/// Routine filter / *Clear all* popover as `< 1 of N ⌄ >` on the card, even
/// while the card is closed, anchored above the pill. Right-clicking again,
/// pressing Escape, or clicking outside closes it without opening the card.
#[test]
fn right_clicking_review_pill_opens_filter_popover_and_toggles_or_dismisses() {
    let (mut view, _, _) = surface();
    idle(&mut view);
    let routine = Uuid::new_v4();
    let mut entry = item();
    entry.routine = routine;
    entry.name = "South American news".into();
    view.review.items = vec![entry];
    view.review.count = 86;
    view.review.routines = vec![share(routine, "South American news", 86, 0, 50)];
    view.review.open = false;
    view.review.pending = None;
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 700.0);
    view.composer_rect();
    view.draw(&mut Scene::new(), Affine::IDENTITY);

    let pill = view
        .composer_shell
        .as_ref()
        .and_then(|s| s.review())
        .expect("unread decision cards pill is in the composer");
    let (px, py) = (pill.x + pill.w * 0.5, pill.y + pill.h * 0.5);

    // Right-click opens the popover without opening the card.
    assert!(view.context_menu(px, py));
    assert!(view.review.menu);
    assert!(!view.review.open);
    view.draw(&mut Scene::new(), Affine::IDENTITY);

    let menu = view
        .review_menu_at()
        .expect("popover drawn while card is closed");
    assert!(
        menu.y + menu.h <= pill.y,
        "popover sits above the composer pill: {menu:?} vs {pill:?}"
    );
    let first_row = view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::Show(0))
        .map(|(_, rect, _)| *rect)
        .expect("All routines row is in targets");
    let (rx, ry) = (
        first_row.x + first_row.w * 0.5,
        first_row.y + first_row.h * 0.5,
    );
    assert!(view.review_covers(rx, ry));
    view.pointer = (rx, ry);
    assert_eq!(view.cursor_icon(), winit::window::CursorIcon::Default);
    assert!(
        view.review_pointer((0.0, 0.0), rx, ry),
        "hovering a row in the closed-card popover repaints"
    );

    // Right-clicking the pill again toggles the popover closed.
    assert!(view.context_menu(px, py));
    assert!(!view.review.menu);
    assert!(!view.review.open);

    // Re-open, then press Escape: closes the popover and returns focus to composer.
    assert!(view.context_menu(px, py));
    assert!(view.review.menu);
    assert_eq!(
        view.review_key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()),
        Some(true)
    );
    assert!(!view.review.menu);
    assert!(!view.review.open);
    assert_eq!(view.focus, Focus::Composer);

    // Re-open, draw, then left-click outside: closes the popover without opening the card.
    assert!(view.context_menu(px, py));
    view.draw(&mut Scene::new(), Affine::IDENTITY);
    assert!(view.mouse_down(10.0, 10.0));
    assert!(!view.review.menu);
    assert!(!view.review.open);
}

/// Choosing a Routine, *All routines*, or *Clear all…* from the unread decision
/// cards pill's right-click popover acts immediately and opens the card.
#[test]
fn choosing_routine_all_or_clear_from_pill_popover_opens_card() {
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let routine = Uuid::new_v4();
    let mut entry = item();
    entry.routine = routine;
    entry.name = "South American news".into();
    view.review.items = vec![entry];
    view.review.count = 86;
    view.review.routines = vec![share(routine, "South American news", 86, 0, 50)];
    view.review.open = false;
    view.review.pending = None;
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 700.0);
    view.composer_rect();
    view.draw(&mut Scene::new(), Affine::IDENTITY);
    let _ = commands.try_iter().count();

    let pill = view.composer_shell.as_ref().unwrap().review().unwrap();
    let (px, py) = (pill.x + pill.w * 0.5, pill.y + pill.h * 0.5);

    // 1. Clicking *Clear all 86…* from the closed pill opens confirmation directly;
    //    clicking *Cancel* closes the card back since none was open before.
    assert!(view.context_menu(px, py));
    view.draw(&mut Scene::new(), Affine::IDENTITY);
    let clear = view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::ClearAll)
        .map(|(_, rect, _)| *rect)
        .expect("Clear all row");
    assert!(view.mouse_down(clear.x + clear.w * 0.5, clear.y + clear.h * 0.5));
    assert!(!view.review.menu);
    assert!(view.review.open, "Clear all opens the confirmation card");
    assert_eq!(view.review.confirm, Some(None));
    assert!(view.review_action(Part::CancelClear));
    assert_eq!(view.review.confirm, None);
    assert!(
        !view.review.open,
        "Cancel closes back to the chat when no card was selected"
    );

    // 2. Clicking *All routines* when filter is already None still opens the card.
    assert!(view.context_menu(px, py));
    view.draw(&mut Scene::new(), Affine::IDENTITY);
    let all = view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::Show(0))
        .map(|(_, rect, _)| *rect)
        .expect("All routines row");
    assert!(view.mouse_down(all.x + all.w * 0.5, all.y + all.h * 0.5));
    assert!(!view.review.menu);
    assert!(view.review.open, "All routines opens the card");
    view.close_review();
    view.review.pending = None;
    let _ = commands.try_iter().count();

    // 3. Clicking a specific Routine filters to it and opens the card.
    assert!(view.context_menu(px, py));
    view.draw(&mut Scene::new(), Affine::IDENTITY);
    let one = view
        .review
        .targets
        .iter()
        .find(|(part, _, _)| *part == Part::Show(1))
        .map(|(_, rect, _)| *rect)
        .expect("Specific routine row");
    assert!(view.mouse_down(one.x + one.w * 0.5, one.y + one.h * 0.5));
    assert!(!view.review.menu);
    assert!(view.review.open);
    assert_eq!(view.review.filter, Some(routine));
    assert!(matches!(
        commands.try_recv(),
        Ok(Command::RoutineReview {
            command: wire::Command::Reviews {
                routine: Some(r),
                ..
            },
            ..
        }) if r == routine
    ));
}

/// Right-clicking an open decision card's header opens the same filter popover
/// anchored to `< 1 of N ⌄ >`.
#[test]
fn right_clicking_open_review_card_header_opens_filter_popover() {
    let (mut view, _, _) = surface();
    idle(&mut view);
    let routine = Uuid::new_v4();
    let mut entry = item();
    entry.routine = routine;
    entry.name = "South American news".into();
    queued(
        &mut view,
        &entry,
        86,
        vec![share(routine, "South American news", 86, 0, 50)],
    );
    view.viewport = Rect::new(0.0, 0.0, 1000.0, 700.0);
    view.composer_rect();
    view.draw(&mut Scene::new(), Affine::IDENTITY);

    let header = view.review.header.expect("open card header");
    let (hx, hy) = (header.x + header.w * 0.5, header.y + header.h * 0.5);
    assert!(!view.review.menu);
    assert!(view.context_menu(hx, hy));
    assert!(view.review.menu);
    view.draw(&mut Scene::new(), Affine::IDENTITY);
    assert!(view.review_menu_at().is_some());
}
