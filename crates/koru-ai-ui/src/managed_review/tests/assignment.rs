// SPDX-License-Identifier: MPL-2.0

use super::*;
use koru_ai_wire::bot_threads::{Answer, Command as C, Response as R};
use std::sync::mpsc::Receiver;

fn assignment(thread: ChatId) -> wire::ReviewItem {
    let mut item = waiting(&["EU only", "Include US"], true);
    item.routine = Uuid::nil();
    item.card = Uuid::nil();
    item.reply = Uuid::nil();
    item.name = "Compare vendor pricing".into();
    item.question.as_mut().unwrap().thread = thread;
    item.question.as_mut().unwrap().thread_kind = Some("conversation".into());
    item.assignment_origin = Some(wire::AssignmentOrigin {
        entity_kind: "task".into(),
        workspace_id: Uuid::new_v4(),
        document_id: Some(Uuid::new_v4()),
        node_id: Some(Uuid::new_v4()),
        title_snapshot: "Specs".into(),
    });
    item
}

fn pane() -> (ChatSurface, Receiver<Command>, ChatId) {
    let (mut view, commands, _) = surface();
    idle(&mut view);
    let thread = view.managed.as_ref().unwrap().thread();
    view.managed
        .as_mut()
        .unwrap()
        .snapshot
        .conversation
        .label
        .purpose = BotChatPurpose::Additional;
    view.review = Default::default();
    view.show_assignment_attention(thread);
    assert!(view.assignment_attention_open());
    (view, commands, thread)
}

fn deliver(view: &mut ChatSurface, commands: &Receiver<Command>, items: Vec<wire::ReviewItem>) {
    let Command::RoutineReview {
        request,
        thread,
        command:
            wire::Command::Reviews {
                bot,
                thread: filter,
                before: None,
                routine: None,
            },
    } = commands.try_recv().expect("first review page")
    else {
        panic!("unexpected command")
    };
    assert_eq!(filter, view.review.assignment);
    let page = wire::ReviewPage {
        bot: bot.as_uuid(),
        count: items.len() as u64,
        items,
        next: None,
        routines: vec![],
    };
    assert!(view.apply_update(Update::RoutineReview {
        thread,
        request,
        result: Ok(wire::Response::Reviews { page })
    }));
}

fn tick(view: &mut ChatSurface, boot: Uuid, summary_rev: u64) {
    let thread = view.managed.as_ref().unwrap().thread();
    view.managed_observed(
        thread,
        managed::Feed {
            boot,
            summary_rev,
            cursor: 1,
            gap: false,
            entries: vec![],
        },
    );
}

#[test]
fn a_lone_hop_pause_is_actionable_in_the_room_and_main_until_the_exact_receipt() {
    for stop in [false, true] {
        let (mut side, side_jobs, thread) = pane();
        let (mut main, main_jobs, _) = surface();
        idle(&mut main);
        main.review = Default::default();
        let bot = side.review_subject().unwrap().0;
        main.managed
            .as_mut()
            .unwrap()
            .snapshot
            .conversation
            .label
            .bot_id = bot;
        let mut item = assignment(thread);
        item.question = None;
        if stop {
            // An additional conversation upgraded via AddParticipant.
            item.assignment_origin = None;
        }
        item.review = Some("room_hop_pause".into());
        let target = item.occurrence;
        item.room_hop_pause = Some(koru_ai_core::bots::references::RoomHopPause {
            thread: thread.as_uuid(),
            target,
            hop_limit: 4,
            hop_count: 4,
        });
        let mut room =
            crate::managed_surface::tests::fixture_room(&[bot.as_uuid(), Uuid::new_v4()]);
        room.pause_target = Some(target);
        room.paused_reason = Some("hop_limit".into());
        side.managed.as_mut().unwrap().snapshot.room = Some(room);
        main.refresh_reviews();
        deliver(&mut main, &main_jobs, vec![item.clone()]);
        assert!(main.review_label().is_some());
        assert!(main.open_routine_result(bot, target));
        deliver(&mut side, &side_jobs, vec![item]);
        draw(&mut side, 440.);
        draw(&mut main, 820.);
        assert_eq!(side.review_actions(), main.review_actions());
        assert!(side.review_words().1.contains("4"));
        assert!(
            side.review_parts().contains(&Part::Action(0))
                && side.review_parts().contains(&Part::StopWaiting)
        );
        let (here, jobs, there, other) = if stop {
            (&mut main, &main_jobs, &mut side, &side_jobs)
        } else {
            (&mut side, &side_jobs, &mut main, &main_jobs)
        };
        let label = if stop {
            "Stop here"
        } else {
            "Continue 4 more rounds"
        };
        let key = here
            .attention_card_semantics()
            .unwrap()
            .controls
            .into_iter()
            .find(|c| c.name == label)
            .unwrap()
            .key;
        assert!(here.attention_card_activate(key));
        assert!(!here.attention_card_activate(key));
        let Command::Engine {
            thread: called,
            command,
        } = jobs.try_recv().unwrap()
        else {
            panic!()
        };
        assert_eq!(called, thread);
        let (id, room, head) = match command {
            C::ContinueRoom { id, thread, target } if !stop => (id, thread, target),
            C::StopRoom { id, thread, target } if stop => (id, thread, target),
            _ => panic!("wrong Room command"),
        };
        assert_eq!((room, head), (thread, target));
        let receipt = |request| {
            if stop {
                R::Stopped {
                    request,
                    cancelled: 1,
                    replayed: false,
                }
            } else {
                R::Changed {
                    request,
                    replayed: false,
                }
            }
        };
        here.managed_reply(thread, receipt(Uuid::new_v4()));
        assert!(here.review.open);
        assert!(here.managed_reply(thread, receipt(id)));
        assert!(!here.review.open);
        assert!(!here.attention_card_activate(key));
        tick(there, Uuid::new_v4(), 17);
        deliver(there, other, vec![]);
        assert!(!there.review.open);
    }
}

fn draw(view: &mut ChatSurface, width: f32) {
    view.viewport = Rect::new(0., 0., width, 760.);
    view.composer_hit_rect = Rect::new(16., 690., width - 32., 54.);
    view.working_bot = Some(crate::work_view::WorkingBot {
        face: 3,
        name: "Market".into(),
        pose: Default::default(),
    });
    view.draw_review(&mut Scene::new(), Affine::IDENTITY);
}

#[test]
fn side_and_main_settle_the_same_question_in_either_direction_on_the_existing_feed() {
    for from_side in [true, false] {
        let (mut side, side_jobs, thread) = pane();
        let (mut main, main_jobs, _) = surface();
        idle(&mut main);
        main.review = Default::default();
        let bot = side.review_subject().unwrap().0;
        main.managed
            .as_mut()
            .unwrap()
            .snapshot
            .conversation
            .label
            .bot_id = bot;
        let item = assignment(thread);
        main.refresh_reviews();
        deliver(&mut main, &main_jobs, vec![item.clone()]);
        assert!(main.open_routine_result(bot, item.occurrence));
        deliver(&mut side, &side_jobs, vec![item.clone()]);
        draw(&mut side, 480.);
        draw(&mut main, 840.);
        assert_eq!(main.review_words().1, side.review_words().1);
        assert_eq!(main.review_actions(), side.review_actions());
        assert_eq!(main.review_back_label(), "Back to chat");
        assert_eq!(side.review_back_label(), "Back to thread");
        let (here, commands, there, other) = if from_side {
            (&mut side, &side_jobs, &mut main, &main_jobs)
        } else {
            (&mut main, &main_jobs, &mut side, &side_jobs)
        };
        let semantics = here.attention_card_semantics().unwrap();
        let choice = semantics
            .controls
            .iter()
            .find(|c| c.name == "Include US")
            .unwrap()
            .key;
        assert!(here.attention_card_activate(choice));
        assert!(
            !here.attention_card_activate(choice),
            "only one decision while pending"
        );
        assert!(here.review.open, "queue admission is not settlement");
        let Command::Engine {
            thread: called,
            command:
                C::Answer {
                    id,
                    question,
                    answer:
                        Answer::Questions {
                            answers: Some(values),
                        },
                },
        } = commands.try_recv().unwrap()
        else {
            panic!("expected Answer")
        };
        assert_eq!(called, thread);
        assert_eq!(question, item.occurrence);
        assert_eq!(values[0].question_id, "q1");
        let reply = |request| R::Answered {
            request,
            question,
            continued: false,
            replayed: false,
        };
        here.managed_reply(thread, reply(Uuid::new_v4()));
        assert!(here.review.open, "a stale receipt cannot settle the card");
        assert!(here.managed_reply(thread, reply(id)));
        assert!(!here.review.open);
        assert!(!here.attention_card_activate(choice));
        let boot = Uuid::new_v4();
        tick(there, boot, 2);
        deliver(there, other, vec![]);
        assert!(!there.review.open);
        assert_eq!(there.attention_card_revision(), 0);
        assert!(there.attention_card_semantics().is_none());
        assert!(there.focus == Focus::Composer);
        tick(there, boot, 2);
        assert!(
            other.try_recv().is_err(),
            "unchanged stamp does not refresh"
        );
    }
}

#[test]
fn side_requests_the_exact_thread_before_boot_and_escape_retires_a_pending_read() {
    let (mut view, jobs, thread) = pane();
    let old = view.review.pending.as_ref().unwrap().0;
    let _ = jobs.try_recv().unwrap();
    assert_eq!(
        view.review_key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()),
        Some(true)
    );
    assert!(!view.assignment_attention_open());
    let mut opened = crate::managed::tests::opened();
    opened.snapshot.conversation.chat.id = thread;
    opened.snapshot.conversation.label.purpose = BotChatPurpose::Additional;
    let bot = opened.snapshot.conversation.label.bot_id;
    view.leave_managed();
    view.show_assignment_attention(thread);
    assert!(jobs.try_recv().is_err());
    view.managed_opened(opened);
    let stale = wire::ReviewPage {
        bot: bot.as_uuid(),
        count: 0,
        items: vec![],
        next: None,
        routines: vec![],
    };
    assert!(!view.review_response(thread, old, Ok(wire::Response::Reviews { page: stale })));
    let exact = assignment(thread);
    let mut items: Vec<_> = (0..16).map(|_| assignment(ChatId::new())).collect();
    items.push(exact.clone());
    deliver(&mut view, &jobs, items);
    assert_eq!(view.review_question().unwrap().id, exact.occurrence);
    assert!(view.dismiss_assignment_attention());
    assert!(view.focus == Focus::Composer);
    tick(&mut view, Uuid::new_v4(), 9);
    assert!(
        jobs.try_recv().is_err(),
        "closing the pane card ends its subscription"
    );
}

#[test]
fn denied_read_is_explicit_and_a_hidden_pane_never_resubscribes_on_its_own() {
    let (mut view, jobs, thread) = pane();
    let Command::RoutineReview { request, .. } = jobs.try_recv().unwrap() else {
        panic!()
    };
    let failure = koru_ai_wire::Failure {
        code: "forbidden".into(),
        message: "".into(),
        retryable: false,
        details: Default::default(),
    };
    assert!(view.review_response(thread, request, Err(failure)));
    assert_eq!(view.review_words().1, t(view.lang, Words::AssignDenied));
    assert_eq!(view.review_actions()[0].0, Part::Retry);
    assert!(view.review_action(Part::Retry));
    deliver(&mut view, &jobs, vec![assignment(thread)]);
    let now = Instant::now();
    view.drain_in_background(now);
    tick(&mut view, Uuid::new_v4(), 4);
    view.drain_in_background(now + std::time::Duration::from_secs(20));
    assert!(jobs.try_recv().is_err());
    view.maintain(now + std::time::Duration::from_secs(30));
    deliver(&mut view, &jobs, vec![]);
    assert!(!view.assignment_attention_open());
}

#[test]
fn approval_preserves_exact_choice_and_stale_controls_cannot_answer_a_replacement() {
    let (mut view, jobs, thread) = pane();
    let mut approval = assignment(thread);
    let denied = Uuid::new_v4().to_string();
    approval.question.as_mut().unwrap().prompt=serde_json::from_value(serde_json::json!({
        "kind":"approval","summary":"Save page",
        "choices":[{"id":Uuid::new_v4().to_string(),"label":"Allow once","intent":"allow"},{"id":denied,"label":"Reject","intent":"reject"}]
    })).unwrap();
    let second = assignment(thread);
    deliver(&mut view, &jobs, vec![approval.clone(), second.clone()]);
    draw(&mut view, 480.);
    let stale = view
        .attention_card_semantics()
        .unwrap()
        .controls
        .into_iter()
        .find(|c| c.name == "Allow once")
        .unwrap()
        .key;
    assert!(view.review_action(Part::Count));
    assert!(view.review_action(Part::Show(1)));
    draw(&mut view, 480.);
    assert!(!view.attention_card_activate(stale));
    assert!(jobs.try_recv().is_err());
    assert!(view.review_action(Part::Previous));
    draw(&mut view, 480.);
    assert!(!view.attention_card_activate(stale));
    assert!(view.review_action(Part::Action(1)));
    let Command::Engine {
        thread: called,
        command: command @ C::Answer { .. },
    } = jobs.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(called, thread);
    assert!(
        matches!(&command,C::Answer{question,answer:Answer::Approval{choice:Some(id),decision:koru_ai_wire::bot_threads::ApprovalDecision::Reject},..} if *question==approval.occurrence && id.to_string()==denied)
    );
    assert!(view.managed_failed(
        thread,
        command,
        koru_ai_wire::Failure {
            code: "conflict".into(),
            message: "".into(),
            retryable: false,
            details: Default::default()
        }
    ));
    deliver(&mut view, &jobs, vec![second]);
    assert!(!view.review.open);
    assert!(jobs.try_recv().is_err(), "no decision replay");
}

#[test]
fn card_layout_keeps_measured_targets_inside_the_panel_and_the_composer_live() {
    let (mut view, jobs, thread) = pane();
    let item = assignment(thread);
    deliver(&mut view, &jobs, vec![item, assignment(thread)]);
    assert!(!view.has_unsent_draft());
    view.composer.set_text("Keep my alternative instructions");
    assert!(view.has_unsent_draft());
    view.review.selected.as_mut().unwrap().text =
        "### Compare vendors\n\n- Europe\n- North America\n\n".repeat(30);
    for lang in koru_i18n::Lang::ALL {
        view.lang = lang;
        for width in [280., 480., 840.] {
            let capture = koru_draw::inspect::Frame::begin(
                1,
                Affine::IDENTITY,
                vello::kurbo::Rect::new(0., 0., width as f64, 760.),
            );
            draw(&mut view, width);
            let snapshot = capture.finish();
            let records = &snapshot.records;
            let panel = records
                .iter()
                .position(|r| r.name == "FloatingPanel")
                .unwrap();
            for name in [
                "Routine review face",
                "Routine review needs you",
                "Routine review result",
                "Routine review actions",
            ] {
                let record = records
                    .iter()
                    .find(|r| r.name == name)
                    .unwrap_or_else(|| panic!("missing {name}"));
                let mut parent = record.parent;
                while let Some(i) = parent {
                    if i == panel {
                        break;
                    }
                    parent = records[i].parent;
                }
                assert_eq!(parent, Some(panel));
            }
            assert!(view.review.scroll_max > 0.);
            let body = view.review.body.unwrap();
            let footer = view.review.footer.unwrap();
            assert!(body.h > 0. && body.y + body.h <= footer.y + 0.01);
            assert!(footer.y + footer.h < view.composer_hit_rect.y);
            let semantics = view.attention_card_semantics().unwrap();
            assert!(semantics.details.contains("Specs"));
            assert!(semantics.name.contains(t(lang, Words::AssignmentNeedsYou)));
            assert!(semantics.controls.len() >= 5);
            for c in &semantics.controls {
                let r = c.bounds;
                assert!(
                    r.w > 0.
                        && r.h > 0.
                        && r.x >= 0.
                        && r.x + r.w <= width + 0.5
                        && r.y >= 0.
                        && r.y + r.h < view.composer_hit_rect.y,
                    "{} {lang:?} {width} {r:?}",
                    c.name
                );
                assert!(view.attention_card_focus(c.key));
                assert_eq!(view.attention_card_semantics().unwrap().focus, c.key);
            }
        }
    }
    assert_eq!(
        view.review_key(&Key::Named(NamedKey::Escape), None, ModifiersState::empty()),
        Some(true)
    );
    assert!(view.focus == Focus::Composer);
    assert_eq!(view.composer.text(), "Keep my alternative instructions");
}
