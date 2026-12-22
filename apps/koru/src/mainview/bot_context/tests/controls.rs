// SPDX-License-Identifier: MPL-2.0
//! The Routine controls in the Bot's pane (P4.3 piece 4): the real Bot link,
//! the context frame and the window's host, all in memory. The owner is the
//! test: it answers each command, or does not.
use super::routines::{
    answer, detail_answer, detail_page, detail_request, held, item, lines, page, request,
    select_detail, setup,
};
use super::*;
use crate::bots::routines::control::Refusal;
use crate::bots::view::context_library::ROUTINES_SECTION;
use crate::bots::view::context_routines::{
    decide_key,
    detail::{ACCESS_CANCEL, ACCESS_SAVE, ACCESS_WORKSPACE, CHANGE_ACCESS, EDIT_TIMING},
    details_key, test_key, toggle_key,
};
use koru_ai_core::bots::routines::*;
use koru_ai_core::bots::{BotAccess, BotCommand, BotResponse};
use koru_delegate_core::{DeviceId, RoutineControlOutcome, ScheduleId, SchedulePauseReason};
use koru_delegate_schedule::{ScheduleName, ScheduleState};

const MINUTE: i64 = 60_000;
/// A time well inside this year, so its date is said without the year.
fn soon() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        / MINUTE
        * MINUTE
}
fn state(on: bool) -> ScheduleState {
    let owner = DeviceId::new();
    if on {
        ScheduleState::Active { owner }
    } else {
        ScheduleState::Paused {
            owner,
            reason: SchedulePauseReason::Manual,
        }
    }
}
fn routine(name: &str, on: bool, next: RoutineNextObservation) -> BotRoutineListItem {
    let mut row = item();
    row.live = BotRoutineLiveObservation::Current {
        name: ScheduleName::new(name).unwrap(),
        definition_revision: 2,
        state: state(on),
        next,
        recurrence: None,
    };
    row
}
fn paused(name: &str) -> BotRoutineListItem {
    routine(name, false, RoutineNextObservation::Inactive {})
}
fn listing(bot: &Bot, items: Vec<BotRoutineListItem>) -> BotRoutineListPage {
    let mut listed = page(bot);
    listed.items = items;
    listed
}
/// The lines the pane shows, one per element.
fn said(v: &MainView) -> Vec<String> {
    lines(v).split('\n').map(str::to_owned).collect()
}
fn says(v: &MainView, line: &str) -> bool {
    said(v).iter().any(|shown| shown == line)
}
fn disabled(v: &MainView, key: Key) -> Option<bool> {
    v.bot_context
        .with_frame(|frame| frame.node(key).map(|node| node.disabled))
        .flatten()
}
fn label(v: &MainView, key: Key) -> Option<String> {
    v.bot_context
        .with_frame(|frame| {
            frame.node(key).and_then(|node| match node.label.as_ref()? {
                koru_draw::el::Name::Text(value) => Some(value.clone()),
                koru_draw::el::Name::Key(key) => {
                    Some(koru_i18n::t(koru_i18n::Lang::En, *key).to_owned())
                }
            })
        })
        .flatten()
}
/// The one control the pane sent, if it sent one.
fn control(commands: &Receiver<Command>) -> Option<(u64, ScheduleId, BotCommand)> {
    let mut sent: Vec<_> = commands
        .try_iter()
        .filter_map(|command| match command {
            Command::RoutineControl {
                seq,
                schedule,
                command,
                ..
            } => Some((seq, schedule, *command)),
            _ => None,
        })
        .collect();
    assert!(sent.len() <= 1, "one press is one command");
    sent.pop()
}
fn reply(
    v: &mut MainView,
    tx: &SyncSender<Answer>,
    bot: &Bot,
    seq: u64,
    schedule: ScheduleId,
    result: Result<BotResponse, Refusal>,
) {
    tx.send(Answer::RoutineControl {
        seq,
        bot: bot.id,
        schedule,
        result,
    })
    .unwrap();
    held(v).shown_pass(None);
    v.sync_bot_context();
}
fn confirmed(schedule: ScheduleId, action: BotRoutineControlAction, on: bool) -> BotResponse {
    BotResponse::RoutineControl {
        control: BotRoutineControl {
            importance: Default::default(),
            schedule_id: schedule,
            action,
            outcome: RoutineControlOutcome::Applied,
            definition_revision: 3,
            state: state(on),
            next: if on {
                RoutineNextObservation::Exact {
                    at_ms: soon() + 5 * MINUTE,
                }
            } else {
                RoutineNextObservation::Inactive {}
            },
        },
    }
}
/// Answer the list read the pane asked for by itself.
fn reread(
    v: &mut MainView,
    commands: &Receiver<Command>,
    tx: &SyncSender<Answer>,
    bot: &Bot,
    listed: BotRoutineListPage,
) {
    let seq = request(v, commands);
    answer(v, tx, bot, seq, Ok(listed));
}
fn next_line(at_ms: i64) -> String {
    format!(
        "Next: {}",
        crate::bots::view::context_routines::date(koru_i18n::Lang::En, at_ms)
    )
}

#[test]
fn routine_search_filters_rendered_and_actionable_rows_together() {
    use crate::bots::view::context_library::SEARCH;
    use winit::keyboard::{Key, ModifiersState, NamedKey};
    let (mut v, _w) = on_document();
    let bot = bot();
    let items: Vec<_> = (0..12).map(|i| paused(&format!("Digest {i}"))).collect();
    let hidden = details_key(items[0].schedule_id);
    let found = details_key(items[11].schedule_id);
    setup(&mut v, &bot, listing(&bot, items));
    assert_eq!(label(&v, SEARCH).as_deref(), Some("Search routines"));
    assert!(v.bot_context_action(SEARCH));
    let mods = ModifiersState::empty();
    assert!(v.bot_context_key(&Key::Character("11".into()), Some("11"), mods));
    assert!(says(&v, "Digest 11") && !says(&v, "Digest 0"));
    assert!(!v.bot_context.keys().contains(&hidden));
    assert!(v.bot_context.action(hidden).is_none());
    assert!(v.bot_context.action(found).is_some());
    assert!(v.bot_context_key(&Key::Named(NamedKey::Escape), None, mods));
    assert!(says(&v, "Digest 0") && v.bot_context.action(hidden).is_some());
}

#[test]
fn routine_control_list_shows_each_routines_next_time_and_true_state() {
    let (mut v, _w) = on_document();
    let bot = bot();
    let at = soon() + 90 * MINUTE;
    let on = routine(
        "Morning reading",
        true,
        RoutineNextObservation::Exact { at_ms: at },
    );
    let off = paused("Weekly digest");
    let elsewhere = routine(
        "Owned elsewhere",
        true,
        RoutineNextObservation::OwnerLocal {},
    );
    let (on_id, off_id) = (on.schedule_id, off.schedule_id);
    setup(&mut v, &bot, listing(&bot, vec![on, off, elsewhere]));
    // The heading is Routines, and no row calls a Routine a schedule.
    assert_eq!(label(&v, ROUTINES_SECTION).as_deref(), Some("Routines"));
    let shown = lines(&v);
    assert!(
        !shown.contains("Upcoming") && !shown.contains("Schedule"),
        "{shown}"
    );
    for name in ["Morning reading", "Weekly digest", "Owned elsewhere"] {
        assert!(says(&v, name), "{name}");
    }
    // The switch says on or off; off is paused, so no row says Paused
    // beside it (2026-11-24). Beside the switch, when it runs next, at a
    // glance ("We should add next run", 2026-11-24): "in 1h" to the eye,
    // the exact time to assistive technology; only for the exact one.
    assert!(!says(&v, "Paused"), "{shown}");
    assert!(says(&v, &next_line(at)), "{shown}");
    assert_eq!(
        v.bot_context
            .with_frame(|frame| frame.named("Routine next").count())
            .unwrap(),
        1,
        "only the Routine with an exact next run: {shown}"
    );
    assert_eq!(
        koru_i18n::fill(
            koru_i18n::t(koru_i18n::Lang::En, koru_i18n::Key::BotsRoutineNextIn),
            &[&koru_i18n::time::relative_narrow(
                koru_i18n::Lang::En,
                0,
                90 * MINUTE
            )]
        ),
        "in 1h"
    );
    // The switch is the state, for the eye and for assistive technology.
    let data = v
        .bot_context
        .data
        .as_ref()
        .unwrap()
        .routines
        .as_ref()
        .unwrap();
    assert_eq!(data.switch_state(toggle_key(on_id)), Some(true));
    assert_eq!(data.switch_state(toggle_key(off_id)), Some(false));
    assert_eq!(data.switch_state(details_key(on_id)), None);
    assert_eq!(
        label(&v, toggle_key(on_id)).as_deref(),
        Some("Pause Morning reading")
    );
    assert_eq!(
        label(&v, toggle_key(off_id)).as_deref(),
        Some("Turn on Weekly digest")
    );
    // Every control of a row is reachable from the keyboard, in row order.
    let keys = v.bot_context.keys();
    let at = |key| keys.iter().position(|found| *found == key).unwrap();
    assert!(at(toggle_key(on_id)) < at(details_key(on_id)));
    assert!(at(details_key(on_id)) < at(toggle_key(off_id)));
    assert!(!keys.contains(&test_key(off_id)));
    assert!(!keys.contains(&test_key(on_id)));
    // Run now remains available inside each selected routine.
    assert!(v.bot_context_action(details_key(off_id)));
    assert_eq!(disabled(&v, test_key(off_id)), Some(false));
    assert!(v.bot_context_action(crate::bots::view::context_routines::BACK));
    assert!(v.bot_context_action(details_key(on_id)));
    assert_eq!(disabled(&v, test_key(on_id)), Some(false));
}

#[test]
fn add_routine_modal_publishes_fields_and_rejects_closed_form_actions() {
    use crate::bots::view::context_routines::ADD;
    use koru_workspace_host::accessibility::{ControlPart, ViewSlot, WindowSlot};
    let (mut v, mut w) = on_document();
    let bot = bot();
    let (commands, _tx) = setup(&mut v, &bot, listing(&bot, vec![]));
    assert!(v.bot_context_action(ADD));
    assert!(v.delegation.is_some());
    let cx = crate::mainview::accessibility::Shell {
        window: WindowSlot::from_raw(9),
        view: ViewSlot::from_raw(3),
        viewport: v.viewport,
        lang: koru_i18n::Lang::En,
    };
    v.seat_accessibility(cx.window);
    let instance = v
        .delegation
        .as_ref()
        .unwrap()
        .routine_creation
        .as_ref()
        .unwrap()
        .instance;
    let field = cx.instance("bot-routine-create", instance + 1, ControlPart::ROOT);
    let task = cx.instance("bot-routine-create", instance + 2, ControlPart::ROOT);
    let node = v.routine_creation_semantics(&cx).unwrap();
    assert!(
        node.children
            .iter()
            .any(|node| node.occurrence == field && node.role == accesskit::Role::TextInput)
    );
    assert!(v.accessibility_action(
        &mut w.ws,
        field,
        accesskit::Action::SetValue,
        Some(&accesskit::ActionData::Value("Price watch".into()))
    ));
    assert!(v.accessibility_action(
        &mut w.ws,
        task,
        accesskit::Action::SetValue,
        Some(&accesskit::ActionData::Value("Report changes".into()))
    ));
    assert!(v.delegation.as_ref().unwrap().ready());
    let cancel = cx.instance("bot-routine-create", instance + 13, ControlPart::ROOT);
    assert!(v.accessibility_action(&mut w.ws, cancel, accesskit::Action::Click, None));
    assert!(v.delegation.is_none());
    assert!(v.bot_context_action(ADD));
    assert!(!v.accessibility_action(
        &mut w.ws,
        field,
        accesskit::Action::SetValue,
        Some(&accesskit::ActionData::Value("stale".into()))
    ));
    assert!(
        v.delegation
            .as_ref()
            .unwrap()
            .schedule_name
            .value()
            .is_empty()
    );
    assert!(
        !commands
            .try_iter()
            .any(|command| matches!(command, Command::CreateRoutine { .. }))
    );
}

#[test]
fn routine_control_zone_line_for_an_owner_and_a_non_owner() {
    for (zone, line) in [
        (
            RoutineOwnerZoneObservation::ThisComputer {
                iana: "Europe/Zurich".into(),
            },
            "Time zone: Europe/Zurich, this computer",
        ),
        (
            RoutineOwnerZoneObservation::OwnerLocal {},
            "Time zone: Owner local",
        ),
        (
            RoutineOwnerZoneObservation::Fixed {
                iana: "Asia/Tokyo".into(),
            },
            "Time zone: Asia/Tokyo",
        ),
    ] {
        let (mut v, _w) = on_document();
        let bot = bot();
        let on = routine(
            "Morning reading",
            true,
            RoutineNextObservation::OwnerLocal {},
        );
        let id = on.schedule_id;
        let listed = listing(&bot, vec![on]);
        let (commands, tx) = setup(&mut v, &bot, listed.clone());
        assert!(v.bot_context_action(details_key(id)));
        let (seq, ..) = detail_request(&mut v, &commands);
        let mut detail = detail_page(&bot, &listed, id);
        let owned = matches!(zone, RoutineOwnerZoneObservation::ThisComputer { .. });
        let at = soon() + 30 * MINUTE;
        if let RoutineDetailLive::Current {
            owner_zone, next, ..
        } = &mut detail.live
        {
            *owner_zone = zone;
            if owned {
                *next = RoutineNextObservation::Exact { at_ms: at };
            }
        }
        detail_answer(&mut v, &tx, &bot, seq, id, Ok(detail));
        let timing = lines(&v);
        assert_eq!(timing.contains("Next: Owner local"), !owned, "{timing}");
        assert!(v.bot_context_action(EDIT_TIMING));
        assert_eq!(
            v.delegation
                .as_ref()
                .unwrap()
                .routine
                .as_ref()
                .unwrap()
                .zone,
            line
        );
    }
}

#[test]
fn routine_control_access_edit_is_unavailable_while_on_and_says_why() {
    let (mut v, _w) = on_document();
    let bot = bot();
    let on = routine(
        "Morning reading",
        true,
        RoutineNextObservation::OwnerLocal {},
    );
    let off = paused("Weekly digest");
    let (on_id, id) = (on.schedule_id, off.schedule_id);
    let listed = listing(&bot, vec![on, off]);
    let (commands, tx) = setup(&mut v, &bot, listed.clone());
    select_detail(&mut v, &commands, &tx, &bot, on_id);
    assert!(v.bot_context_action(crate::bots::view::context_routines::menu_key(on_id)));
    assert!(v.run_menu_action_for_test(
        crate::mainview::MenuSubject::Routine { schedule: on_id },
        crate::mainview::MenuAction::RoutineAccess
    ));
    // On: the control is there, cannot be pressed, and the reason is said.
    assert_eq!(disabled(&v, CHANGE_ACCESS), Some(true));
    assert!(!v.bot_context_action(CHANGE_ACCESS));
    assert!(says(&v, "Pause this Routine to change its access."));
    // Access now, what it means, and the access it was set up with.
    assert!(says(
        &v,
        "Access: create pages; edit created or 2 selected pages."
    ));
    assert!(says(
        &v,
        "Asks before editing pages it didn't create or wasn't given."
    ));
    assert!(lines(&v).contains("Access at setup"));

    // Back from access returns to this routine; back again opens the list.
    assert!(v.bot_context_action(crate::bots::view::context_routines::BACK));
    // Paused: the choices open on what the Routine has.
    assert!(v.bot_context_action(crate::bots::view::context_routines::BACK));
    assert!(v.bot_context_action(details_key(id)));
    let (seq, ..) = detail_request(&mut v, &commands);
    detail_answer(
        &mut v,
        &tx,
        &bot,
        seq,
        id,
        Ok(detail_page(&bot, &listed, id)),
    );
    assert!(v.run_menu_action_for_test(
        crate::mainview::MenuSubject::Routine { schedule: id },
        crate::mainview::MenuAction::RoutineAccess
    ));
    assert_eq!(disabled(&v, CHANGE_ACCESS), Some(false));
    assert!(!says(&v, "Pause this Routine to change its access."));
    assert!(v.bot_context_action(CHANGE_ACCESS));
    assert!(says(&v, "A new Routine starts with the default access."));
    assert!(!says(&v, "Saving removes the 2 pages selected at setup."));
    let retained_pages = held(&mut v)
        .routines
        .detail
        .snapshot
        .as_ref()
        .unwrap()
        .selected_pages
        .clone();
    assert_eq!(retained_pages.len(), 2);
    assert_eq!(
        label(&v, ACCESS_WORKSPACE).as_deref(),
        Some("Whole workspace")
    );
    assert!(v.bot_context_action(ACCESS_WORKSPACE));
    assert!(
        says(&v, "Can edit any page in this Bot's home workspace.")
            || lines(&v).contains("Can edit any page in ")
    );
    assert!(v.bot_context_action(ACCESS_SAVE));
    let (seq, schedule, command) = control(&commands).expect("one access edit");
    assert_eq!(schedule, id);
    assert!(matches!(
        &command,
        BotCommand::UpdateRoutineAccess {
            expected_grant_revision: 1,
            access: BotAccess::Workspace,
            selected_pages,
            ..
        } if *selected_pages == retained_pages
    ));
    // Pending: Saving…, and neither Save nor Cancel can be pressed.
    assert_eq!(label(&v, ACCESS_SAVE).as_deref(), Some("Saving…"));
    assert_eq!(disabled(&v, ACCESS_SAVE), Some(true));
    assert_eq!(disabled(&v, ACCESS_CANCEL), Some(true));
    reply(
        &mut v,
        &tx,
        &bot,
        seq,
        id,
        Err(Refusal::code("routine_run_in_progress")),
    );
    assert!(says(
        &v,
        "A run of this Routine is still in progress. Change its access when it finishes."
    ));
    // Asked again, and saved: the row shows the access the owner confirmed.
    assert!(v.bot_context_action(ACCESS_SAVE));
    let (seq, ..) = control(&commands).unwrap();
    reply(
        &mut v,
        &tx,
        &bot,
        seq,
        id,
        Ok(BotResponse::RoutineAccess {
            access: BotRoutineAccess {
                schedule_id: id,
                grant_revision: 2,
                access: BotAccess::Workspace,
                selected_page_count: 2,
            },
        }),
    );
    assert!(says(&v, "Access: pages in this Bot's home workspace."));
    assert_eq!(disabled(&v, ACCESS_SAVE), None, "the choices closed");
}

#[test]
fn routine_level_form_accessibility_and_an_independent_retry() {
    use crate::mainview::delegate::{Hit, Phase};
    use koru_ai_core::bots::queue::Level;
    use koru_api_client::bot_routines as wire;
    let (mut v, _w) = on_document();
    let bot = bot();
    let mut row = routine("Morning", true, RoutineNextObservation::OwnerLocal {});
    let id = row.schedule_id;
    let listed = listing(&bot, vec![row.clone()]);
    let (commands, tx) = setup(&mut v, &bot, listed.clone());
    assert!(v.bot_context_action(details_key(id)));
    let (seq, ..) = detail_request(&mut v, &commands);
    let mut detail = detail_page(&bot, &listed, id);
    detail.objective = Some("Summarize the morning".into());
    detail.importance = Level::Low;
    detail_answer(&mut v, &tx, &bot, seq, id, Ok(detail));
    assert!(v.bot_context_action(EDIT_TIMING));
    let modal = v.delegation.as_mut().unwrap();
    assert!(!modal.controls().contains(&Hit::Importance(Level::Low)));
    let host = modal.routine_creation.as_mut().unwrap();
    assert_eq!(host.importance, Level::Low);
    assert!(host.set_support(true));
    assert!(modal.controls().contains(&Hit::PriorityPicker));
    assert!(!modal.controls().contains(&Hit::Importance(Level::High)));
    modal.activate_with_engine(&mut v.engine, Hit::PriorityPicker);
    assert_eq!(modal.focused(), Some(Hit::Importance(Level::Low)));
    assert!(!modal.controls().contains(&Hit::Submit));
    assert_eq!(
        modal.key(
            &mut v.engine,
            &InputKey::Named(NamedKey::Escape),
            None,
            ModifiersState::empty()
        ),
        crate::mainview::delegate::modal::Outcome::Keep,
    );
    assert_eq!(modal.focused(), Some(Hit::PriorityPicker));
    modal.activate_with_engine(&mut v.engine, Hit::PriorityPicker);
    let options =
        crate::bots::view::routine_modal::form::published(&mut v.engine, modal, v.viewport);
    let low = options
        .iter()
        .find(|o| o.hit == Hit::Importance(Level::Low))
        .unwrap();
    assert_eq!(low.selected, Some(true));
    assert!(low.bounds.is_some());
    assert_eq!(options.len(), 3);
    assert!(low.label.contains("Low"));
    assert!(modal.controls().contains(&Hit::Importance(Level::High)));
    modal.activate_with_engine(&mut v.engine, Hit::Importance(Level::High));
    modal.schedule_name.set_text(&mut v.engine, "New morning");
    let chord = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    assert!(v.delegation_key(&InputKey::Named(NamedKey::Enter), None, chord));
    let mut level = None;
    let mut definition = None;
    for cmd in commands.try_iter() {
        match cmd {
            Command::RoutineControl { seq, .. } => definition = Some(seq),
            Command::CreateRoutine {
                request, command, ..
            } => {
                assert!(
                    matches!(*command,wire::Command::SetImportance{routine,level:Level::High,..} if routine==id.as_uuid())
                );
                level = Some(request);
            }
            _ => {}
        }
    }
    assert!(
        definition.is_none(),
        "the definition waits for priority confirmation"
    );
    assert!(!v.maintain_routine_timing());
    tx.send(Answer::CreatedRoutine {
        bot: bot.id,
        request: level.unwrap(),
        result: Err(Refusal::code("invalid_request")),
    })
    .unwrap();
    held(&mut v).shown_pass(None);
    assert!(v.maintain_routine_timing());
    let modal = v.delegation.as_ref().unwrap();
    assert_eq!(
        modal.phase,
        Phase::Editing {
            problem: Some(koru_i18n::Key::ImportanceRejected)
        }
    );
    assert_eq!(
        modal.routine_creation.as_ref().unwrap().importance,
        Level::High
    );
    assert!(v.delegation_key(&InputKey::Named(NamedKey::Enter), None, chord));
    let mut retry = None;
    for cmd in commands.try_iter() {
        match cmd {
            Command::RoutineControl { .. } => panic!("the owner has not confirmed priority"),
            Command::CreateRoutine { request, .. } => retry = Some(request),
            _ => {}
        }
    }
    let request = retry.unwrap();
    row.importance = Level::High;
    tx.send(Answer::CreatedRoutine {
        bot: bot.id,
        request,
        result: Ok(wire::Response::ImportanceSet {
            request,
            item: row,
            replayed: false,
        }),
    })
    .unwrap();
    held(&mut v).shown_pass(None);
    assert!(v.maintain_routine_timing());
    let seq = commands
        .try_iter()
        .find_map(|cmd| match cmd {
            Command::RoutineControl { seq, .. } => Some(seq),
            _ => None,
        })
        .expect("save definition after the owner confirms priority");
    reply(
        &mut v,
        &tx,
        &bot,
        seq,
        id,
        Ok(confirmed(id, BotRoutineControlAction::Edit, true)),
    );
    assert!(v.maintain_routine_timing());
    assert!(v.delegation.is_none());
}

#[test]
fn routine_control_edit_timing_saves_name_and_time_in_one_command() {
    use crate::mainview::delegate::{Hit, Phase};
    let (mut v, _w) = on_document();
    let bot = bot();
    let on = routine(
        "Morning reading",
        true,
        RoutineNextObservation::OwnerLocal {},
    );
    let id = on.schedule_id;
    let listed = listing(&bot, vec![on]);
    let (commands, tx) = setup(&mut v, &bot, listed.clone());
    select_detail(&mut v, &commands, &tx, &bot, id);
    v.bot_context.focus = Some(EDIT_TIMING);
    assert!(v.bot_context_action(EDIT_TIMING));
    // The dialog is the existing recurrence picker, with the name, and
    // nothing of a run: no task, agent, folder or access.
    let modal = v.delegation.as_ref().expect("the timing dialog");
    assert!(modal.routine.as_ref().is_some_and(|routine| routine.on));
    assert_eq!(modal.schedule_name.value(), "Morning reading");
    let ring = modal.controls();
    assert_eq!(ring.first(), Some(&Hit::ScheduleName));
    assert!(ring.contains(&Hit::ScheduleDaily) && ring.contains(&Hit::Submit));
    assert!(!ring.iter().any(|hit| matches!(
        hit,
        Hit::Objective | Hit::Agent(_) | Hit::Scope(_) | Hit::RunOnce | Hit::Repeat
    )));
    let shown = v.delegation_sentences();
    assert!(shown.contains(&"Edit timing".to_owned()), "{shown:?}");
    assert!(shown.contains(&"Save".to_owned()), "{shown:?}");
    assert!(
        shown.contains(&"This Routine is on. The new time applies right away.".to_owned()),
        "{shown:?}"
    );
    assert!(
        shown.contains(&"Time zone: Owner local".to_owned()),
        "{shown:?}"
    );
    // Type a new name and a new time, then Save from the keyboard.
    let modal = v.delegation.as_mut().unwrap();
    modal
        .schedule_name
        .set_text(&mut v.engine, "Evening reading");
    modal.repeat.advanced.set_text(&mut v.engine, "30 18 * * *");
    modal.repeat.advanced_changed(&mut v.engine);
    let chord = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    assert!(v.delegation_key(&InputKey::Named(NamedKey::Enter), None, chord));
    let (seq, schedule, command) = control(&commands).expect("one Save is one command");
    assert_eq!(schedule, id);
    let BotCommand::EditRoutine {
        expected_definition_revision,
        expected_name,
        name,
        recurrence,
        ..
    } = command
    else {
        panic!("an edit of the Routine")
    };
    assert_eq!(expected_definition_revision, 2);
    assert_eq!(expected_name.as_str(), "Morning reading");
    assert_eq!(name.as_str(), "Evening reading");
    assert_eq!(recurrence.cron().as_str(), "30 18 * * *");
    // Saving…, until the owner answers.
    assert_eq!(v.delegation.as_ref().unwrap().phase, Phase::Scheduling);
    let shown = v.delegation_sentences();
    assert!(shown.contains(&"Saving…".to_owned()), "{shown:?}");
    assert!(!v.maintain_routine_timing());
    // Changed meanwhile: the form comes back with what was typed.
    reply(
        &mut v,
        &tx,
        &bot,
        seq,
        id,
        Err(Refusal::code("revision_conflict")),
    );
    assert!(v.maintain_routine_timing());
    let modal = v.delegation.as_ref().unwrap();
    assert_eq!(
        modal.phase,
        Phase::Editing {
            problem: Some(koru_i18n::Key::BotsRoutineErrChanged)
        }
    );
    assert_eq!(modal.schedule_name.value(), "Evening reading");
    assert_eq!(modal.repeat.advanced.value(), "30 18 * * *");
    // The latest is read, and the next Save names it.
    reread(&mut v, &commands, &tx, &bot, listed.clone());
    let (seq2, ..) = detail_request(&mut v, &commands);
    let mut latest = detail_page(&bot, &listed, id);
    if let RoutineDetailLive::Current {
        definition_revision,
        ..
    } = &mut latest.live
    {
        *definition_revision = 5;
    }
    detail_answer(&mut v, &tx, &bot, seq2, id, Ok(latest));
    assert!(v.delegation_key(&InputKey::Named(NamedKey::Enter), None, chord));
    let (seq, _, command) = control(&commands).expect("the second Save");
    assert!(matches!(
        command,
        BotCommand::EditRoutine {
            expected_definition_revision: 5,
            ..
        }
    ));
    reply(
        &mut v,
        &tx,
        &bot,
        seq,
        id,
        Ok(confirmed(id, BotRoutineControlAction::Edit, true)),
    );
    assert!(v.maintain_routine_timing());
    // Applied: the dialog is gone, the keyboard is back where it was, and
    // the pane shows the new name.
    assert!(v.delegation.is_none());
    assert_eq!(v.bot_context.focus, Some(EDIT_TIMING));
    v.sync_bot_context();
    assert!(says(&v, "Evening reading"));
}

#[test]
fn routine_control_a_routine_waiting_for_a_decision_is_marked_and_leads_to_it() {
    let (mut v, _w) = on_document();
    let bot = bot();
    let waiting = paused("Weekly digest");
    let quiet = paused("Morning reading");
    let (id, quiet_id) = (waiting.schedule_id, quiet.schedule_id);
    let BotRoutineLocalConversations::Available { items, .. } = &waiting.local_conversations else {
        panic!()
    };
    let chat = koru_ai_core::ChatId::parse(&items[0].chat_id.to_string()).unwrap();
    let (commands, _tx) = setup(&mut v, &bot, listing(&bot, vec![waiting, quiet]));
    // Nothing waits: nothing is marked.
    assert!(!says(&v, "A Routine of this Bot needs you."));
    assert_eq!(disabled(&v, decide_key(id)), None);
    // The window's activity read says that conversation needs the person.
    v.explore.bots_mut().activity_read_for_test(
        vec![koru_ai_core::bots::BotActivity {
            bot_id: bot.id,
            chat_id: chat,
            state: koru_ai_core::bots::BotActivityState::NeedsYou,
        }],
        false,
        std::time::Instant::now(),
    );
    v.sync_bot_context();
    // The Bot's pane and the Routine both say so, in words.
    assert!(says(&v, "A Routine of this Bot needs you."));
    assert!(says(&v, "Needs you: a run is waiting for your decision."));
    assert_eq!(
        label(&v, decide_key(id)).as_deref(),
        Some("Open to decide: Weekly digest")
    );
    assert_eq!(
        disabled(&v, decide_key(quiet_id)),
        None,
        "only that Routine"
    );
    // It leads to the conversation, where the approval card is.
    assert!(v.bot_context_action(decide_key(id)));
    assert!(commands.try_iter().any(|command| matches!(
        command,
        Command::RoutineLabel { chat: asked, .. } if asked == chat
    )));
    // A Run still going under a paused Routine is said too.
    v.explore.bots_mut().activity_read_for_test(
        vec![koru_ai_core::bots::BotActivity {
            bot_id: bot.id,
            chat_id: chat,
            state: koru_ai_core::bots::BotActivityState::Running,
        }],
        false,
        std::time::Instant::now(),
    );
    v.sync_bot_context();
    assert!(says(&v, "A run in progress will finish."));
    assert!(!says(&v, "A Routine of this Bot needs you."));
}

#[test]
fn routine_control_restore_lists_are_shown_on_the_routines() {
    use crate::bots::routines::control::Restored;
    let (mut v, _w) = on_document();
    let bot = bot();
    let needs = paused("Weekly digest");
    let still = routine(
        "Morning reading",
        true,
        RoutineNextObservation::OwnerLocal {},
    );
    let fine = paused("Inbox sweep");
    let (needs_id, still_id) = (needs.schedule_id, still.schedule_id);
    let listed = listing(&bot, vec![needs, still, fine]);
    let (commands, tx) = setup(&mut v, &bot, listed.clone());
    assert!(!says(&v, "Routines stay paused until you turn them on."));
    // A Restore made elsewhere in the window reaches every tab of the Bot.
    v.bot_routines_restored(
        bot.id,
        &Restored {
            needing_access: vec![needs_id],
            still_on: vec![still_id],
        },
    );
    reread(&mut v, &commands, &tx, &bot, listed);
    assert!(says(&v, "Routines stay paused until you turn them on."));
    assert!(says(&v, "These Routines may still be on: Morning reading"));
    assert_eq!(
        said(&v)
            .iter()
            .filter(|line| *line == "Choose access again")
            .count(),
        1,
        "on the one Routine whose access cannot be read"
    );
}

#[test]
fn routine_control_every_word_the_pane_says_is_in_all_eight_languages() {
    use koru_i18n::Key as W;
    let keys = [
        W::BotsRoutineOn,
        W::BotsRoutinePausedState,
        W::BotsRoutineTurningOn,
        W::BotsRoutinePausing,
        W::BotsRoutineChecking,
        W::BotsRoutineTurnOnName,
        W::BotsRoutinePauseName,
        W::BotsRoutineNextAt,
        W::BotsRoutineNextOwnerLocal,
        W::BotsRoutineRunWillFinish,
        W::BotsRoutineTest,
        W::BotsRoutineTestStarting,
        W::BotsRoutineTestAvailableAt,
        W::BotsRoutineTestNotStarted,
        W::BotsRoutineEditTiming,
        W::BotsRoutineSave,
        W::BotsRoutineSaving,
        W::BotsRoutineInvalidTime,
        W::BotsRoutineOnEditNotice,
        W::BotsRoutineAccessNowDefault,
        W::BotsRoutineAccessNowWorkspace,
        W::BotsRoutineAccessAsks,
        W::BotsRoutineAccessAnyPage,
        W::BotsRoutineAccessAnyPageHome,
        W::BotsRoutineChangeAccess,
        W::BotsRoutineAccessChoiceDefault,
        W::BotsRoutineAccessChoiceWorkspace,
        W::BotsRoutineAccessStartsDefault,
        W::BotsRoutineAccessClearsPages,
        W::BotsRoutineErrGone,
        W::BotsRoutineErrWrongOwner,
        W::BotsRoutineErrWorkspace,
        W::BotsRoutineErrBotTrashed,
        W::BotsRoutineErrLifecyclePending,
        W::BotsRoutineErrBotArchived,
        W::BotsRoutineErrOperationPending,
        W::BotsRoutineErrChanged,
        W::BotsRoutineErrNotBound,
        W::BotsRoutineErrDeleted,
        W::BotsRoutineErrElsewhere,
        W::BotsRoutineErrPending,
        W::BotsRoutineErrUnavailable,
        W::BotsRoutineErrOther,
        W::BotsRoutineErrNotReady,
        W::BotsRoutineErrBotPaused,
        W::BotsRoutineErrBotIsArchived,
        W::BotsRoutineErrAccessUnreadable,
        W::BotsRoutineErrAccessApplying,
        W::BotsRoutineErrPauseToTest,
        W::BotsRoutineErrMinuteTaken,
        W::BotsRoutineErrTestBusy,
        W::BotsRoutineErrPauseForAccess,
        W::BotsRoutineErrRunInProgress,
        W::BotsRoutineErrAccessPending,
        W::BotsRoutineErrPageRights,
        W::BotsRoutineHistoryTitle,
        W::BotsRoutineRan,
        W::BotsRoutineMissed,
        W::BotsRoutineSkippedBusy,
        W::BotsRoutineTestRan,
        W::BotsRoutineTestMissed,
        W::BotsRoutineTestSkippedBusy,
        W::BotsRoutineNothingRan,
        W::BotsRoutineHistoryOlder,
        W::BotsRoutineZone,
        W::BotsRoutineZoneThisComputer,
        W::BotsRoutineZoneOwnerLocal,
        W::BotsRoutineNeedsYou,
        W::BotsRoutineOpenDecision,
        W::BotsRoutinesNeedYou,
        W::BotsRoutinesWillPauseOne,
        W::BotsRoutinesWillPauseMany,
        W::BotsRoutinesWillPauseAny,
        W::BotsRoutinesPausingForLifecycle,
        W::BotsRoutinesStayPaused,
        W::BotsRoutineChooseAccessAgain,
        W::BotsRoutinesMayStillBeOn,
        W::BotsRestoredCheckRoutines,
    ];
    assert_eq!(keys.len(), 78, "every string this piece added");
    for key in keys {
        let english = koru_i18n::t(koru_i18n::Lang::En, key);
        // A Routine is never called a schedule to a person.
        assert!(!english.to_lowercase().contains("schedule"), "{english}");
        let mut seen = std::collections::HashSet::new();
        for lang in koru_i18n::Lang::ALL {
            let words = koru_i18n::t(lang, key);
            assert!(!words.trim().is_empty(), "{lang:?} {key:?}");
            assert_eq!(
                words.matches("{}").count(),
                english.matches("{}").count(),
                "{lang:?} {key:?}"
            );
            seen.insert(words);
        }
        // Written for each language, not English copied eight times. A few
        // short words are the same in two or three languages.
        assert!(seen.len() >= 5, "{key:?}: {seen:?}");
    }
}

/// **Routines follow the design** (Steven, 2026-11-24). The list says how
/// many, offers *+ Add*, and each row says when it runs in words; a
/// Routine's page says what it does, with *Edit* and *Run now* and its
/// runs. Edit is the Routine form prefilled — name, task and timing — and
/// its Save sends the task too. New routine keeps to the device's time;
/// its *Advanced*, after Monthly, takes a cron rule in place of the days
/// and the time (2026-11-24: the suggestions went, "allow the user to enter
/// the cron string, say advanced").
#[test]
fn routines_follow_the_design() {
    use crate::bots::view::context_routines::ADD;
    use crate::mainview::delegate::{Hit, modal};
    let (mut v, _w) = on_document();
    let bot = bot();
    let mut on = routine(
        "Mentions of Koru",
        true,
        RoutineNextObservation::OwnerLocal {},
    );
    if let BotRoutineLiveObservation::Current { recurrence, .. } = &mut on.live {
        *recurrence = Some(koru_recurrence::RecurrenceRule::floating(
            koru_recurrence::CronExpression::parse("0 8 * * *").unwrap(),
        ));
    }
    let id = on.schedule_id;
    let listed = listing(&bot, vec![on]);
    let (commands, tx) = setup(&mut v, &bot, listed.clone());
    for line in [
        "1 routine",
        "+ Add",
        "Mentions of Koru",
        "Every day at 8:00 AM",
    ] {
        assert!(says(&v, line), "{line}: {}", lines(&v));
    }
    // The page.
    assert!(v.bot_context_action(details_key(id)));
    let (seq, ..) = detail_request(&mut v, &commands);
    let mut detail = detail_page(&bot, &listed, id);
    detail.objective = Some("Look for posts that mention Koru.".into());
    detail_answer(&mut v, &tx, &bot, seq, id, Ok(detail));
    // The instructions are a note, opened by a link, never the page's text
    // (2026-11-24).
    assert!(!says(&v, "Look for posts that mention Koru."));
    for line in [
        "← All routines",
        "More actions",
        "Edit routine",
        "Run now: Mentions of Koru",
        "Runs",
    ] {
        assert!(says(&v, line), "{line}: {}", lines(&v));
    }
    // Edit previews the current instructions. A settings save preserves them.
    assert!(v.bot_context_action(EDIT_TIMING));
    let modal = v.delegation.as_mut().expect("the Edit dialog");
    assert!(
        modal
            .routine_creation
            .as_ref()
            .is_some_and(|host| host.editing)
    );
    assert_eq!(modal.objective.value(), "Look for posts that mention Koru.");
    let ring = modal.controls();
    assert!(ring.contains(&Hit::EditInstructions) && ring.contains(&Hit::Submit));
    assert!(!ring.contains(&Hit::Objective));
    assert!(
        !ring
            .iter()
            .any(|hit| matches!(hit, Hit::ScheduleAdvanced | Hit::ScheduleZoned))
    );
    modal.schedule_name.set_text(&mut v.engine, "Koru mentions");
    let outcome = modal.activate_with_engine(&mut v.engine, Hit::Submit);
    let modal::Outcome::SaveRoutineTiming { objective, .. } = &outcome else {
        panic!("Save is the Routine's edit")
    };
    assert_eq!(
        objective.as_deref(),
        Some("Look for posts that mention Koru.")
    );
    v.delegation = None;
    // New routine: no suggestions; *Advanced* after Monthly.
    v.bot_context_action(crate::bots::view::context_routines::BACK);
    assert!(v.bot_context_action(ADD));
    let modal = v.delegation.as_mut().expect("New routine");
    let ring = modal.controls();
    let monthly = ring.iter().position(|hit| *hit == Hit::ScheduleMonthly);
    assert_eq!(
        monthly.and_then(|at| ring.get(at + 1)),
        Some(&Hit::ScheduleCustom)
    );
    assert!(!ring.contains(&Hit::ScheduleAdvanced));
    let form = |modal: &modal::Delegation, engine: &mut koru_draw::text::TextEngine| {
        crate::bots::view::routine_modal::form::published(engine, modal, (900.0, 1200.0))
    };
    let shown = form(modal, &mut v.engine);
    assert!(shown.iter().any(|c| c.hit == Hit::ScheduleCustom
        && c.label == "Advanced"
        && c.selected == Some(false)));
    assert!(!shown.iter().any(|c| c.hit == Hit::ScheduleAdvanced));
    // Chosen, the cron field takes the caret, in place of the time.
    modal
        .schedule_name
        .set_text(&mut v.engine, "Every ten minutes");
    modal.objective.set_text(&mut v.engine, "Check the inbox.");
    modal.activate_with_engine(&mut v.engine, Hit::ScheduleCustom);
    assert_eq!(modal.focused(), Some(Hit::ScheduleAdvanced));
    let ring = modal.controls();
    assert!(ring.contains(&Hit::ScheduleAdvanced) && !ring.contains(&Hit::ScheduleTime));
    let shown = form(modal, &mut v.engine);
    assert!(
        shown
            .iter()
            .any(|c| c.hit == Hit::ScheduleCustom && c.selected == Some(true))
    );
    assert!(
        shown
            .iter()
            .filter(|c| matches!(c.hit, Hit::ScheduleDaily | Hit::ScheduleHourly))
            .all(|c| c.selected == Some(false)),
        "no frequency is chosen beside Advanced"
    );
    assert!(shown.iter().any(|c| c.hit == Hit::ScheduleAdvanced));
    // A rule no chip can say is written, and saved as written.
    modal
        .repeat
        .advanced
        .set_text(&mut v.engine, "*/10 * * * *");
    modal.repeat.advanced_changed(&mut v.engine);
    assert_eq!(
        modal.repeat.rule().map(|rule| rule.cron().parts()),
        Some(
            koru_recurrence::CronExpression::parse("*/10 * * * *")
                .unwrap()
                .parts()
        )
    );
    assert!(modal.ready());
    // One the dialect does not take holds Create back.
    modal.repeat.advanced.set_text(&mut v.engine, "*/5 9 * * *");
    modal.repeat.advanced_changed(&mut v.engine);
    assert!(!modal.ready() && !modal.controls().contains(&Hit::Submit));
    // A frequency chosen again puts the days and time back.
    modal.activate_with_engine(&mut v.engine, Hit::ScheduleDaily);
    let ring = modal.controls();
    assert!(!ring.contains(&Hit::ScheduleAdvanced) && ring.contains(&Hit::ScheduleTime));
    assert!(modal.ready());
}

/// **Delete on a Routine's page asks first** (2026-11-24: "Add support for
/// deleting routines"): the window's confirm names it, Cancel is its
/// default and sends nothing, and a yes sends one Delete at the revision
/// the list confirmed.
#[test]
fn delete_on_a_routines_page_asks_then_sends_one_delete() {
    use crate::bots::view::context_routines::menu_key;
    let (mut v, _w) = on_document();
    let bot = bot();
    let row = routine("Morning reading", true, RoutineNextObservation::Inactive {});
    let id = row.schedule_id;
    let (commands, _tx) = setup(&mut v, &bot, listing(&bot, vec![row]));
    assert!(
        !v.bot_context.keys().contains(&menu_key(id)),
        "on its page only"
    );
    assert!(v.bot_context_action(details_key(id)));
    assert!(v.bot_context_action(menu_key(id)));
    let menu = v.menu.as_ref().unwrap();
    assert_eq!(
        menu.items(),
        crate::mainview::context_menu::routine_detail_items().as_slice()
    );
    assert!(v.run_menu_action_for_test(
        crate::mainview::MenuSubject::Routine { schedule: id },
        crate::mainview::MenuAction::RoutineDelete
    ));
    let (confirm, subject) = v.confirm.as_ref().expect("asks first");
    assert_eq!(confirm.title(), "Delete “Morning reading”?");
    assert!(
        matches!(subject, crate::mainview::ConfirmSubject::DeleteRoutine { schedule, .. } if *schedule == id)
    );
    assert!(v.settle_confirm(false));
    assert!(
        !commands
            .try_iter()
            .any(|command| matches!(command, Command::NativeRoutineControl { .. })),
        "a no sends nothing"
    );

    assert!(v.run_menu_action_for_test(
        crate::mainview::MenuSubject::Routine { schedule: id },
        crate::mainview::MenuAction::RoutineDelete
    ));
    assert!(v.settle_confirm(true));
    let sent: Vec<_> = commands
        .try_iter()
        .filter_map(|command| match command {
            Command::NativeRoutineControl { command, .. } => Some(command),
            _ => None,
        })
        .collect();
    assert!(
        matches!(
            sent.as_slice(),
            [koru_api_client::bot_routines::Command::Delete { routine, revision: 2, .. }]
                if *routine == id.as_uuid()
        ),
        "one Delete"
    );
    // The pane is read again each frame, as the window draws it.
    v.sync_bot_context();
    assert!(says(&v, "Deleting…"));
}

#[test]
fn inbox_editor_loads_the_routine_without_opening_its_bot_chat() {
    use crate::mainview::delegate::Hit;
    use koru_api_client::bot_routines as wire;
    let (mut v, _w) = on_document();
    let bot = bot();
    let row = routine("Read the news", true, RoutineNextObservation::Inactive {});
    let id = row.schedule_id;
    let listed = listing(&bot, vec![row]);
    assert!(v.open_queue(Default::default()));
    let tab = v.tabs().active_tab().id;
    let scope = v.bots_scope(v.current_workspace().unwrap()).unwrap();
    let (link, commands, answers) = BotsLink::test_pair();
    let mut owner = BotView::with_link(bot.id, bot.main_chat, link);
    owner.know_bot_for_test(bot.clone());
    assert!(v.start_card_editor(owner, bot.id, id, tab, scope));
    assert!(v.delegation.is_none());
    let seq = commands
        .try_iter()
        .find_map(|command| match command {
            Command::ReadRoutineDetail {
                seq,
                bot: target,
                schedule,
                ..
            } if target == bot.id && schedule == id => Some(seq),
            _ => None,
        })
        .expect("reads the requested routine directly");
    let mut detail = detail_page(&bot, &listed, id);
    detail.objective = Some("Read the news".into());
    detail_answer_to(&answers, &bot, seq, id, detail);
    assert!(v.sync_queue());
    assert_eq!(v.tabs().active_tab().id, tab);
    assert!(matches!(v.tabs().active_tab().view, TabView::BotQueue(_)));
    let modal = v.delegation.as_ref().expect("editor over the Inbox");
    assert_eq!(modal.schedule_name.value(), "Read the news");
    assert!(modal.routine_creation.as_ref().unwrap().editing);
    let switch =
        crate::bots::view::routine_modal::form::published(&mut v.engine, modal, v.viewport)
            .into_iter()
            .find(|control| control.hit == Hit::RoutineEnabled)
            .unwrap();
    assert_eq!(switch.selected, Some(true));
    let at = switch.bounds.unwrap();
    assert!(v.delegation_mouse_down(at.x + at.w / 2., at.y + at.h / 2.));
    let (seq, request) = commands
        .try_iter()
        .find_map(|command| match command {
            Command::NativeRoutineControl {
                seq,
                command:
                    wire::Command::Enable {
                        id: request,
                        routine,
                        enabled: false,
                        ..
                    },
                ..
            } if routine == id.as_uuid() => Some((seq, request)),
            _ => None,
        })
        .expect("directly loaded routine can be paused");
    let modal = v.delegation.as_ref().unwrap();
    assert!(modal.routine.as_ref().unwrap().on);
    assert!(!modal.controls().contains(&Hit::Submit));
    let BotResponse::RoutineControl { control } =
        confirmed(id, BotRoutineControlAction::Pause, false)
    else {
        unreachable!()
    };
    answers
        .send(Answer::NativeRoutineControl {
            seq,
            bot: bot.id,
            schedule: id,
            result: Ok(wire::Response::Enabled {
                request,
                control,
                first_enabled: false,
                replayed: false,
            }),
        })
        .unwrap();
    v.sync_queue();
    v.maintain_routine_timing();
    let modal = v.delegation.as_ref().unwrap();
    assert!(!modal.routine.as_ref().unwrap().on);
    assert!(modal.controls().contains(&Hit::Submit));
    assert!(v.delegation_key(
        &InputKey::Named(NamedKey::Escape),
        None,
        ModifiersState::empty()
    ));
    v.sync_queue();
    assert!(v.queue.editor.is_none());
    assert_eq!(v.tabs().active_tab().id, tab);
}

/// Edited settings are confirmed by the owner before the instructions
/// page opens, so following the link never silently discards the draft.
#[test]
fn dirty_editor_waits_for_save_before_opening_instructions() {
    use crate::mainview::delegate::Hit;
    let (mut v, _w) = on_document();
    let bot = bot();
    let row = routine("Morning reading", true, RoutineNextObservation::Inactive {});
    let id = row.schedule_id;
    let listed = listing(&bot, vec![row]);
    let (commands, tx) = setup(&mut v, &bot, listed.clone());
    assert!(v.bot_context_action(details_key(id)));
    let (seq, ..) = detail_request(&mut v, &commands);
    let mut detail = detail_page(&bot, &listed, id);
    detail.objective = Some("Read the morning papers.".into());
    detail_answer(&mut v, &tx, &bot, seq, id, Ok(detail));
    assert!(v.bot_context_action(EDIT_TIMING));
    let tabs = v.tabs().len();
    let modal = v.delegation.as_mut().unwrap();
    modal
        .schedule_name
        .set_text(&mut v.engine, "Evening reading");
    modal.focus = modal
        .controls()
        .iter()
        .position(|hit| *hit == Hit::EditInstructions)
        .unwrap();
    assert!(v.delegation_key(
        &InputKey::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(v.tabs().len(), tabs);
    let (seq, schedule, command) = control(&commands).expect("saves the renamed routine");
    assert_eq!(schedule, id);
    assert!(matches!(command, BotCommand::EditRoutine { .. }));
    reply(
        &mut v,
        &tx,
        &bot,
        seq,
        id,
        Ok(confirmed(id, BotRoutineControlAction::Edit, true)),
    );
    assert!(v.maintain_routine_timing());
    assert!(v.delegation.is_none());
    assert_eq!(v.tabs().len(), tabs + 1);
    assert_eq!(v.tabs().active_tab().label, "Evening reading");
}

/// **A Routine's instructions are a note**: the editor opens that note in
/// one tab and it autosaves at the revision read.
#[test]
fn instructions_open_as_a_note_that_saves_itself() {
    use crate::bots::routine_note::{NoteState, RoutineNoteView};
    use std::time::{Duration, Instant};
    let (mut v, mut w) = on_document();
    let bot = bot();
    let row = routine("Morning reading", true, RoutineNextObservation::Inactive {});
    let id = row.schedule_id;
    let listed = listing(&bot, vec![row]);
    let (commands, tx) = setup(&mut v, &bot, listed.clone());
    assert!(v.bot_context_action(details_key(id)));
    let (seq, ..) = detail_request(&mut v, &commands);
    let mut detail = detail_page(&bot, &listed, id);
    detail.objective = Some("Read the morning papers.".into());
    detail_answer(&mut v, &tx, &bot, seq, id, Ok(detail));
    let tabs = v.tabs().len();
    assert!(v.bot_context_action(EDIT_TIMING));
    assert_eq!(v.tabs().len(), tabs);
    let modal = v.delegation.as_mut().expect("routine settings open first");
    modal.focus = modal
        .controls()
        .iter()
        .position(|hit| *hit == crate::mainview::delegate::Hit::EditInstructions)
        .unwrap();
    assert!(v.delegation_key(
        &InputKey::Named(NamedKey::Enter),
        None,
        ModifiersState::empty()
    ));
    assert_eq!(v.tabs().len(), tabs + 1, "a tab of its own");
    assert!(matches!(&v.tabs().active_tab().view,
        TabView::RoutineNote(note)
            if note.source == crate::bots::routine_note::NoteSource::Instructions(id)));
    assert_eq!(v.tabs().active_tab().label, "Morning reading");
    // Asked again from elsewhere, the same tab comes forward.
    let note_at = v.tabs().active();
    let _ = v.select(0);
    assert!(v.open_routine_note(
        bot.id,
        crate::bots::routine_note::NoteSource::Instructions(id),
        "Morning reading"
    ));
    assert_eq!(v.tabs().len(), tabs + 1, "not a second one");
    assert_eq!(v.tabs().active(), note_at);

    // The note itself, over a link the test holds.
    let (link, commands, answers) = crate::bots::link::BotsLink::test_pair();
    let mut note = RoutineNoteView::with_link(
        bot.id,
        crate::bots::routine_note::NoteSource::Instructions(id),
        "Morning reading",
        link,
    );
    note.set_viewport(800.0, 600.0);
    let now = Instant::now();
    note.background(now);
    let Some(Command::ReadRoutineDetail { seq, .. }) = commands.try_iter().next() else {
        panic!("it reads the Routine")
    };
    let mut detail = detail_page(&bot, &listed, id);
    detail.objective = Some("Read the morning papers.".into());
    let (detail_tx, detail_seq) = (answers.clone(), seq);
    detail_answer_to(&detail_tx, &bot, detail_seq, id, detail.clone());
    assert!(note.background(now));
    assert_eq!(note.state(), NoteState::Saved);
    assert_eq!(
        note.text().as_deref().map(str::trim),
        Some("Read the morning papers.")
    );

    // Typing, then quiet: one save, with the page's text, at revision 2.
    let ws = &mut w.ws;
    for ch in [" ", "B", "y", " ", "n", "i", "n", "e", "."] {
        View::key(
            &mut note,
            ws,
            &winit::keyboard::Key::Character(ch.into()),
            Some(ch),
            Default::default(),
        );
    }
    note.background(now);
    assert!(commands.try_iter().next().is_none(), "not while typing");
    let later = Instant::now() + Duration::from_secs(2);
    note.background(later);
    let Some(Command::RoutineControl { seq, command, .. }) = commands.try_iter().next() else {
        panic!("it saves")
    };
    let BotCommand::EditRoutine {
        expected_definition_revision,
        objective: Some(text),
        ..
    } = *command
    else {
        panic!("an edit of the Routine")
    };
    assert_eq!(expected_definition_revision, 2);
    assert!(text.contains("By nine."), "{text}");
    answers
        .send(Answer::RoutineControl {
            seq,
            bot: bot.id,
            schedule: id,
            result: Ok(BotResponse::RoutineControl {
                control: BotRoutineControl {
                    importance: Default::default(),
                    schedule_id: id,
                    action: koru_ai_core::bots::BotRoutineControlAction::Edit,
                    outcome: RoutineControlOutcome::Applied,
                    definition_revision: 3,
                    state: state(true),
                    next: RoutineNextObservation::Inactive {},
                },
            }),
        })
        .unwrap();
    assert!(note.background(later));
    assert_eq!(note.state(), NoteState::Saved);

    // The Bot edits it first: the next save is refused, the note reads
    // again and shows the Bot's version, and says so.
    View::key(
        &mut note,
        ws,
        &winit::keyboard::Key::Character("!".into()),
        Some("!"),
        Default::default(),
    );
    let later = later + Duration::from_secs(2);
    note.background(later);
    let Some(Command::RoutineControl { seq, .. }) = commands.try_iter().next() else {
        panic!("it saves")
    };
    answers
        .send(Answer::RoutineControl {
            seq,
            bot: bot.id,
            schedule: id,
            result: Err(Refusal::code("revision_conflict")),
        })
        .unwrap();
    note.background(later);
    let Some(Command::ReadRoutineDetail { seq, .. }) = commands.try_iter().next() else {
        panic!("it reads the Routine again")
    };
    detail.objective = Some("Read the evening papers.".into());
    detail_answer_to(&answers, &bot, seq, id, detail);
    note.background(later);
    assert_eq!(note.state(), NoteState::ChangedByBot);
    assert_eq!(
        note.text().as_deref().map(str::trim),
        Some("Read the evening papers.")
    );
}

/// Opening a Markdown-formatted Routine objective does not look dirty or save
/// on read, cursor navigation, or close — even when the Bot used alternate
/// Markdown syntax (such as `*` bullets) that Koru normalizes on export.
#[test]
fn markdown_instructions_round_trip_without_spurious_save_until_edited() {
    use crate::bots::routine_note::{NoteSource, NoteState, RoutineNoteView};
    use std::time::{Duration, Instant};

    let (_v, mut w) = on_document();
    let bot = bot();
    let row = routine("State backup", true, RoutineNextObservation::Inactive {});
    let id = row.schedule_id;
    let listed = listing(&bot, vec![row]);

    let (link, commands, answers) = crate::bots::link::BotsLink::test_pair();
    let mut note =
        RoutineNoteView::with_link(bot.id, NoteSource::Instructions(id), "State backup", link);
    note.set_viewport(800.0, 600.0);
    let now = Instant::now();
    note.background(now);
    let Some(Command::ReadRoutineDetail { seq, .. }) = commands.try_iter().next() else {
        panic!("it reads the Routine")
    };
    let mut detail = detail_page(&bot, &listed, id);
    detail.objective = Some(
        "## Goal\n\nKeep state current.\n\n## Steps\n* Check `list_routines`\n* Update open items"
            .into(),
    );
    detail_answer_to(&answers, &bot, seq, id, detail);
    assert!(note.background(now));
    assert_eq!(note.state(), NoteState::Saved);
    let rendered = note.text().expect("markdown text");
    assert!(rendered.contains("## Goal"), "{rendered}");
    assert!(rendered.contains("## Steps"), "{rendered}");
    assert!(rendered.contains("- Check `list_routines`"), "{rendered}");

    // Arrow navigation alone must neither flip state to Saving nor save.
    View::key(
        &mut note,
        &mut w.ws,
        &winit::keyboard::Key::Named(winit::keyboard::NamedKey::ArrowDown),
        None,
        Default::default(),
    );
    assert_eq!(note.state(), NoteState::Saved);
    note.background(now + Duration::from_secs(2));
    assert!(
        commands.try_iter().next().is_none(),
        "untouched Markdown note must not trigger EditRoutine"
    );

    // Dropping untouched also sends no save.
    drop(note);
    assert!(
        commands.try_iter().next().is_none(),
        "closing untouched Markdown note must not trigger EditRoutine"
    );
}

#[test]
fn routine_title_edits_keep_the_schedule_and_markdown_and_use_the_acknowledged_name() {
    use crate::bots::routine_note::{NoteSource, RoutineNoteView};
    use std::time::{Duration, Instant};
    use winit::keyboard::{Key, ModifiersState, NamedKey};

    let (_v, mut w) = on_document();
    let bot = bot();
    let row = routine("Morning", true, RoutineNextObservation::Inactive {});
    let id = row.schedule_id;
    let listed = listing(&bot, vec![row]);
    let (link, commands, answers) = crate::bots::link::BotsLink::test_pair();
    let mut note = RoutineNoteView::with_link(bot.id, NoteSource::Instructions(id), "Old", link);
    note.set_viewport(800., 600.);
    let now = Instant::now();
    note.background(now);
    let Command::ReadRoutineDetail { seq, .. } = commands.try_recv().unwrap() else {
        panic!()
    };
    let mut detail = detail_page(&bot, &listed, id);
    detail.objective = Some("* Keep original list markers".into());
    detail_answer_to(&answers, &bot, seq, id, detail);
    note.background(now);
    assert_eq!(note.title(), "Morning");
    let body = note.text();

    let mut edit = |note: &mut RoutineNoteView, name: &str, end: NamedKey| {
        let ws = &mut w.ws;
        assert!(note.mouse_down(ws, 220., 30., false));
        note.mouse_up(ws);
        assert!(note.key(
            ws,
            &Key::Character("a".into()),
            None,
            ModifiersState::CONTROL
        ));
        assert!(note.key(
            ws,
            &Key::Character(name.into()),
            Some(name),
            ModifiersState::empty()
        ));
        assert!(note.key(ws, &Key::Named(end), None, ModifiersState::empty()));
    };
    edit(&mut note, "Discard", NamedKey::Escape);
    assert_eq!(note.title(), "Morning");
    assert!(commands.try_recv().is_err());
    edit(&mut note, "  News  ", NamedKey::Enter);
    assert_eq!(note.title(), "News");
    let check = |old: &str, new: &str, revision| {
        let Command::RoutineControl { seq, command, .. } = commands.try_recv().unwrap() else {
            panic!()
        };
        let BotCommand::EditRoutine {
            schedule_id,
            expected_name,
            name,
            expected_definition_revision,
            objective,
            recurrence,
            ..
        } = *command
        else {
            panic!()
        };
        assert_eq!(schedule_id, id);
        assert_eq!(expected_definition_revision, revision);
        assert_eq!((expected_name.as_str(), name.as_str()), (old, new));
        assert_eq!(objective, None);
        assert_eq!(
            recurrence,
            koru_recurrence::RecurrenceRule::floating(
                koru_recurrence::CronExpression::parse("0 9 * * *").unwrap()
            )
        );
        seq
    };
    let seq = check("Morning", "News", 2);
    edit(&mut note, "Daily news", NamedKey::Enter);
    assert!(commands.try_recv().is_err());
    answers
        .send(Answer::RoutineControl {
            seq,
            bot: bot.id,
            schedule: id,
            result: Ok(BotResponse::RoutineControl {
                control: BotRoutineControl {
                    importance: Default::default(),
                    schedule_id: id,
                    action: koru_ai_core::bots::BotRoutineControlAction::Edit,
                    outcome: RoutineControlOutcome::Applied,
                    definition_revision: 3,
                    state: state(true),
                    next: RoutineNextObservation::Inactive {},
                },
            }),
        })
        .unwrap();
    note.background(Instant::now() + Duration::from_secs(2));
    check("News", "Daily news", 3);
    assert_eq!(note.text(), body);
}

/// Answer a note's detail read with `detail`.
fn detail_answer_to(
    tx: &SyncSender<Answer>,
    bot: &Bot,
    seq: u64,
    schedule: ScheduleId,
    detail: BotRoutineDetail,
) {
    tx.send(Answer::NativeRoutineDetail {
        seq,
        bot: bot.id,
        schedule,
        result: Ok(koru_api_client::bot_routines::Snapshot {
            detail,
            thread: koru_ai_core::ChatId::new(),
            selected_pages: vec![],
            occurrences: vec![],
            next: None,
        }),
    })
    .unwrap();
}

/// **Seen lists in Routine details**: read with the list,
/// each shown with its count; a name opens the list as a note, one item per
/// line. The note's save names only what changed, and what the Bot added
/// meanwhile comes in at the next quiet read, still *Saved*.
#[test]
fn a_seen_list_only_shows_in_routine_details_and_opens_as_a_note() {
    use crate::bots::routine_note::{NoteSource, NoteState, RoutineNoteView};
    use crate::bots::view::context_routines::seen_key;
    use koru_api_client::bot_routines::{Command as Wire, Response, SeenList};
    use std::time::{Duration, Instant};
    let (mut v, mut w) = on_document();
    let bot = bot();
    let row = routine("Morning reading", true, RoutineNextObservation::Inactive {});
    let id = row.schedule_id;
    let listed = listing(&bot, vec![row]);
    let (commands, tx) = setup(&mut v, &bot, listed);
    held(&mut v).shown_pass(None);
    let seq = commands
        .try_iter()
        .find_map(|command| match command {
            Command::Seen { seq, command, .. } if matches!(*command, Wire::SeenLists { .. }) => {
                Some(seq)
            }
            _ => None,
        })
        .expect("the seen lists are read with the Routines");
    tx.send(Answer::Seen {
        seq,
        bot: bot.id,
        result: Ok(Response::SeenLists {
            lists: vec![SeenList {
                name: "reported-handles".into(),
                count: 2,
                updated_at_ms: 0,
            }],
        }),
    })
    .unwrap();
    held(&mut v).shown_pass(None);
    v.sync_bot_context();
    let key = seen_key("reported-handles");
    assert!(label(&v, key).is_none());
    assert!(!v.bot_context_action(key));
    assert!(v.bot_context_action(details_key(id)));
    v.sync_bot_context();
    assert_eq!(label(&v, key).as_deref(), Some("reported-handles, 2 items"));
    let tabs = v.tabs().len();
    assert!(v.bot_context_action(key));
    assert_eq!(v.tabs().len(), tabs + 1, "a tab of its own");
    assert!(matches!(&v.tabs().active_tab().view,
        TabView::RoutineNote(note) if note.source == NoteSource::Seen("reported-handles".into())));
    assert_eq!(v.tabs().active_tab().label, "reported-handles");

    // The note itself, over a link the test holds.
    let (link, commands, answers) = crate::bots::link::BotsLink::test_pair();
    let mut note = RoutineNoteView::with_link(
        bot.id,
        NoteSource::Seen("reported-handles".into()),
        "reported-handles",
        link,
    );
    note.set_viewport(800.0, 600.0);
    let now = Instant::now();
    note.background(now);
    let Some(Command::Seen { seq, command, .. }) = commands.try_iter().next() else {
        panic!("it reads the list")
    };
    assert!(matches!(*command, Wire::SeenItems { ref list, .. } if list == "reported-handles"));
    let items = |seq, items: &[&str]| Answer::Seen {
        seq,
        bot: bot.id,
        result: Ok(Response::SeenItems {
            list: "reported-handles".into(),
            items: items.iter().map(|item| (*item).to_owned()).collect(),
        }),
    };
    answers.send(items(seq, &["@a", "@b_c"])).unwrap();
    assert!(note.background(now));
    assert_eq!(note.state(), NoteState::Saved);
    assert_eq!(
        note.text().as_deref(),
        Some("@a\n@b_c"),
        "plain lines, nothing escaped"
    );

    // A line changed: one edit that removes the old item and adds the new.
    let ws = &mut w.ws;
    for ch in ["@", "d"] {
        View::key(
            &mut note,
            ws,
            &winit::keyboard::Key::Character(ch.into()),
            Some(ch),
            Default::default(),
        );
    }
    let later = Instant::now() + Duration::from_secs(2);
    note.background(later);
    let Some(Command::Seen { seq, command, .. }) = commands.try_iter().next() else {
        panic!("it saves")
    };
    let Wire::EditSeen { add, remove, .. } = *command else {
        panic!("an edit of the list")
    };
    assert_eq!(
        (add, remove),
        (vec!["@d@a".to_owned()], vec!["@a".to_owned()])
    );
    answers
        .send(Answer::Seen {
            seq,
            bot: bot.id,
            result: Ok(Response::EditedSeen {
                request: uuid::Uuid::new_v4(),
                added: 1,
                removed: 0,
                replayed: false,
            }),
        })
        .unwrap();
    assert!(note.background(later));
    assert_eq!(note.state(), NoteState::Saved);

    // Read again while quiet: the Bot's addition comes in, still *Saved*.
    note.background(later);
    let Some(Command::Seen { seq, .. }) = commands.try_iter().next() else {
        panic!("it reads again for what the Bot added")
    };
    answers.send(items(seq, &["@d@a", "@b_c", "@e"])).unwrap();
    assert!(note.background(later));
    assert_eq!(note.text().as_deref(), Some("@d@a\n@b_c\n@e"));
    assert_eq!(note.state(), NoteState::Saved);
}

/// **The Routines are listed by when they run next** (Steven, 2026-11-25:
/// "Sort routines by what's running next"): soonest first, whatever order
/// the service listed them in; a paused Routine, or one whose next run is
/// not known here, after those.
#[test]
fn routines_are_listed_by_when_they_run_next() {
    let (mut v, _w) = on_document();
    let bot = bot();
    let paused = paused("Weekly digest");
    let later = routine(
        "Evening check",
        true,
        RoutineNextObservation::Exact {
            at_ms: soon() + 7 * 60 * MINUTE,
        },
    );
    let unknown = routine(
        "Owned elsewhere",
        true,
        RoutineNextObservation::OwnerLocal {},
    );
    let sooner = routine(
        "Hourly builders",
        true,
        RoutineNextObservation::Exact {
            at_ms: soon() + 14 * MINUTE,
        },
    );
    setup(
        &mut v,
        &bot,
        listing(&bot, vec![paused, later, unknown, sooner]),
    );
    let shown = lines(&v);
    let at = |name: &str| {
        shown
            .find(name)
            .unwrap_or_else(|| panic!("{name}: {shown}"))
    };
    assert!(at("Hourly builders") < at("Evening check"), "{shown}");
    assert!(at("Evening check") < at("Weekly digest"), "{shown}");
    assert!(
        at("Weekly digest") < at("Owned elsewhere"),
        "the rest keep the service's order: {shown}"
    );
}

/// **New routine sends the model and effort chosen** (Steven, 2026-11-26:
/// "The user and the bot should be able to select the model and the effort
/// the routine runs as"): the form offers the Bot's agent's models, then
/// the chosen one's efforts, and the create command carries both.
#[test]
fn new_routine_sends_the_model_and_effort_chosen() {
    use crate::bots::view::context_routines::ADD;
    use crate::bots::view::routine_modal::form::{Effort, Level, RunModel};
    use koru_workspace_host::accessibility::{ControlPart, ViewSlot, WindowSlot};
    let (mut v, mut w) = on_document();
    let bot = bot();
    let (commands, _tx) = setup(&mut v, &bot, listing(&bot, vec![]));
    assert!(v.bot_context_action(ADD));
    let host = v
        .delegation
        .as_mut()
        .unwrap()
        .routine_creation
        .as_mut()
        .unwrap();
    // The catalog is not read under test: the form is handed the models.
    host.models = vec![
        RunModel {
            id: "claude-haiku".into(),
            label: "Haiku".into(),
            efforts: vec![],
        },
        RunModel {
            id: "claude-opus".into(),
            label: "Opus".into(),
            efforts: vec![
                Effort::Level(Level::Low),
                Effort::Level(Level::High),
                Effort::Level(Level::Max),
            ],
        },
    ];
    let instance = host.instance;
    let cx = crate::mainview::accessibility::Shell {
        window: WindowSlot::from_raw(9),
        view: ViewSlot::from_raw(3),
        viewport: v.viewport,
        lang: koru_i18n::Lang::En,
    };
    v.seat_accessibility(cx.window);
    let at = |id: u64| cx.instance("bot-routine-create", instance + id, ControlPart::ROOT);
    assert!(v.accessibility_action(&mut w.ws, at(18), accesskit::Action::Click, None));
    let names: Vec<String> = v
        .routine_creation_semantics(&cx)
        .unwrap()
        .children
        .iter()
        .filter_map(|node| node.label.clone())
        .collect();
    assert!(names.iter().any(|n| n == "Opus"), "{names:?}");
    // Opus, then High.
    assert!(v.accessibility_action(&mut w.ws, at(102), accesskit::Action::Click, None));
    assert!(v.accessibility_action(&mut w.ws, at(402), accesskit::Action::Click, None));
    for (id, value) in [(1, "Weekly review"), (2, "Review the week carefully")] {
        assert!(v.accessibility_action(
            &mut w.ws,
            at(id),
            accesskit::Action::SetValue,
            Some(&accesskit::ActionData::Value(value.into()))
        ));
    }
    assert!(v.accessibility_action(&mut w.ws, at(14), accesskit::Action::Click, None));
    v.sync_bot_context();
    let sent = commands.try_iter().find_map(|command| match command {
        Command::CreateRoutine { command, .. } => Some(*command),
        _ => None,
    });
    let Some(koru_api_client::bot_routines::Command::Create { run, .. }) = sent else {
        panic!("a create was sent");
    };
    assert_eq!(run.model.as_deref(), Some("claude-opus"));
    assert_eq!(run.effort.as_deref(), Some("high"));
}

/// **A Routine's row answers a right-click** (Steven, 2026-11-26: "Allow
/// me to right click and run"): its menu offers Run now, Edit routine
/// and Delete, and Run now runs it once.
#[test]
fn a_routine_row_right_clicked_offers_run_now_and_runs_it() {
    use crate::mainview::context_menu::{MenuAction, MenuSubject};
    let (mut v, mut w) = on_document();
    let bot = bot();
    let on = routine(
        "Morning reading",
        true,
        RoutineNextObservation::Exact {
            at_ms: soon() + 90 * MINUTE,
        },
    );
    let id = on.schedule_id;
    let (commands, _tx) = setup(&mut v, &bot, listing(&bot, vec![on]));
    let row = super::rect(&v, details_key(id));
    assert!(v.context_menu(&mut w.ws, row.x + row.w / 2.0, row.y + row.h / 2.0));
    let menu = v.menu.as_ref().expect("the row's menu");
    assert!(matches!(menu.subject, MenuSubject::Routine { schedule } if schedule == id));
    assert_eq!(
        menu.items().to_vec(),
        vec![
            MenuAction::RoutineRunNow,
            MenuAction::RoutineEdit,
            MenuAction::Divider,
            MenuAction::RoutineDelete,
        ]
    );
    while commands.try_recv().is_ok() {}
    assert!(v.run_menu_action_for_test(
        MenuSubject::Routine { schedule: id },
        MenuAction::RoutineRunNow
    ));
    assert!(commands.try_iter().any(|command| matches!(
        command,
        Command::NativeRoutineControl {
            command: koru_api_client::bot_routines::Command::RunNow { routine, .. },
            ..
        } if routine == id.as_uuid()
    )));
}
