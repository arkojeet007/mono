// SPDX-License-Identifier: MPL-2.0
use super::*;
use chrono::NaiveDate;
use history::{History, Move};
use koru_ui::date_grid::Control;

fn day(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}
fn enabled(view: &mut QueueView) {
    let snapshot = Arc::get_mut(view.snapshot.as_mut().unwrap()).unwrap();
    snapshot.features = crate::bots_hub::Features {
        importance: true,
        history: true,
        ..Default::default()
    };
}

#[test]
fn changing_importance_keeps_the_card_and_draft_and_replaces_late_page_two() {
    let _theme = crate::tests::lock_theme();
    let mut api = Pages::new((1..=250).map(result).collect());
    api.items.last_mut().unwrap().card.address.routine = Some(uuid(91));
    let mut v = view(250);
    api.publish(&mut v);
    enabled(&mut v);
    api.drive(&mut v);
    v.activate(Action::MoreRows);
    let pending = v.request().unwrap();
    let old = pending.run(&api).unwrap();
    v.select(api.items.last().unwrap().clone());
    type_answer(&mut v, "Still composing");
    for lang in Lang::ALL {
        v.set_viewport(345., 625.);
        render(&mut v, lang);
        assert!(
            !v.controls()
                .iter()
                .any(|(_, label, _, _)| label == t(lang, Key::ImportanceNormal))
        );
    }
    // Another surface can still reorder this routine while the card is open.
    api.version = stamp(2);
    api.items.last_mut().unwrap().card.address.order.level = Level::High;
    api.items.rotate_right(1);
    api.publish(&mut v);
    enabled(&mut v);
    api.drive(&mut v);
    v.receive(Reply::List(v.scope, pending.epoch, stamp(1), Ok(old)));
    assert_eq!(v.id(), Some(result(250).id()));
    assert_eq!(
        v.current.as_ref().unwrap().card.address.order.level,
        Level::High
    );
    assert_eq!(v.draft().text(), "Still composing");
    assert_eq!(v.session.borrow().read, 0);
    let rows = &v.rows.as_ref().unwrap().rows;
    assert_eq!(rows[0].first.order.id, result(250).id());
    assert_eq!(
        rows.iter()
            .map(|r| r.first.order.id)
            .collect::<HashSet<_>>()
            .len(),
        250
    );
    v.back();
    api.drive(&mut v);
    render(&mut v, Lang::En);
    assert!(
        v.controls()
            .iter()
            .any(|(_, label, _, _)| label.contains("High"))
    );
}

struct Archive {
    // At most one outcome per card, exactly like the service.
    items: Vec<HistoryRow<thread::Question>>,
    pages: std::cell::RefCell<Vec<HistorySection>>,
    version: Stamp,
}
fn entry(n: u128, date: NaiveDate, outcome: HistoryOutcome) -> HistoryRow<thread::Question> {
    let mut address = result(n).card.address;
    let mut q = None;
    if outcome == HistoryOutcome::Answered {
        let opened = question(n, false);
        address = opened.card.address;
        let prompt = opened.card.item.question.unwrap().prompt;
        q = Some(thread::Question {
            id: uuid(n),
            turn: uuid(22),
            prompt,
            answer: Some(thread::Answer::Questions {
                answers: Some(vec![thread::QuestionAnswer {
                    question_id: "q".into(),
                    value: thread::QuestionAnswerValue::Text {
                        text: "Tuesday".into(),
                    },
                }]),
            }),
            state: "answered".into(),
            delivery_state: "sent".into(),
            provider_available: false,
        });
    }
    HistoryRow {
        at_ms: date
            .and_hms_opt(11, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
            + n as i64,
        row: Row {
            first: address,
            title: "Reply scout".into(),
            preview: "Short".into(),
            count: 1,
        },
        question: q,
        outcome,
    }
}

impl Archive {
    fn new() -> Self {
        Self {
            items: vec![],
            pages: Default::default(),
            version: stamp(1),
        }
    }
    fn add(&mut self, date: NaiveDate, done: u128, cleared: u128) {
        for i in 0..done + cleared {
            let n = self.items.len() as u128 + 1;
            let outcome = if i >= done {
                HistoryOutcome::Cleared
            } else if i == 0 {
                HistoryOutcome::Answered
            } else {
                HistoryOutcome::Done
            };
            self.items.push(entry(n, date, outcome));
        }
    }
    fn run(&self, v: &mut QueueView) {
        let req = v
            .history
            .as_ref()
            .unwrap()
            .ask(v.scope, v.epoch, v.stamp().unwrap(), &v.zone);
        v.dirty = false;
        v.receive(Reply::History(
            v.scope,
            v.epoch,
            self.version,
            req.run(self),
        ));
    }
}
impl Service for Archive {
    fn thread(&self, _: &T) -> Result<TR, Fault> {
        panic!("history cannot answer")
    }
    fn routine(&self, c: &R) -> Result<RR, Fault> {
        match c {
            R::Review { occurrence, .. } => {
                Pages::new(vec![result(occurrence.as_u128())]).routine(c)
            }
            R::HistoryDays(q) => {
                assert!(!q.include_global);
                let b = &q.boundaries_ms;
                let days = b
                    .windows(2)
                    .map(|w| self.items.iter().any(|r| (w[0]..w[1]).contains(&r.at_ms)))
                    .collect();
                let before_ms = self
                    .items
                    .iter()
                    .map(|r| r.at_ms)
                    .filter(|ms| *ms < b[0])
                    .max();
                let after_ms = self
                    .items
                    .iter()
                    .map(|r| r.at_ms)
                    .filter(|ms| *ms >= *b.last().unwrap())
                    .min();
                Ok(RR::HistoryDays {
                    month: HistoryMonth {
                        stamp: self.version,
                        days,
                        before_ms,
                        after_ms,
                        any: !self.items.is_empty(),
                    },
                })
            }
            R::Handled(q) => {
                assert!(!q.include_global);
                self.pages.borrow_mut().push(q.section);
                let mut counts = HistoryCounts::default();
                let mut rows = vec![];
                for r in self
                    .items
                    .iter()
                    .filter(|r| (q.start_ms..q.end_ms).contains(&r.at_ms))
                {
                    match r.outcome {
                        HistoryOutcome::Done => counts.done += 1,
                        HistoryOutcome::Cleared => counts.cleared += 1,
                        HistoryOutcome::Answered => counts.answered += 1,
                        HistoryOutcome::Replied => counts.replied += 1,
                        _ => unreachable!(),
                    }
                    if (r.outcome == HistoryOutcome::Cleared)
                        == (q.section == HistorySection::Cleared)
                        && q.cursor.is_none_or(|c| r.at_ms > c.at_ms)
                    {
                        rows.push(r.clone());
                    }
                }
                let next = (rows.len() > 50).then(|| HistoryCursor {
                    stamp: self.version,
                    at_ms: rows[49].at_ms,
                    id: rows[49].row.first.order.id,
                });
                rows.truncate(50);
                Ok(RR::Handled {
                    page: HistoryPage {
                        stamp: self.version,
                        counts,
                        rows,
                        next,
                    },
                })
            }
            _ => panic!("history cannot mutate the queue"),
        }
    }
}

fn open(api: &Archive) -> QueueView {
    let mut v = view(0);
    assert!(!v.activate(Action::ViewHistory));
    enabled(&mut v);
    v.session.borrow_mut().answered = 17;
    assert!(v.activate(Action::ViewHistory));
    v.history = Some(History::new(day(12, 16)));
    api.run(&mut v);
    v
}
fn counts(v: &QueueView) -> (u64, u64) {
    let h = v.history.as_ref().unwrap();
    let c = h.handled.page.as_ref().unwrap().counts;
    (c.answered + c.done + c.replied, c.cleared)
}
#[test]
fn live_date_opens_a_calendar_with_waiting_cards_and_cancel_preserves_them() {
    let _theme = crate::tests::lock_theme();
    let mut v = view(6);
    enabled(&mut v);
    let api = Archive::new();
    let pending = total(v.rows.as_ref().unwrap().total);
    assert!(pending > 0);
    render(&mut v, Lang::En);
    assert!(v.frame.as_ref().unwrap().rect_of("Inbox date").is_some());
    assert!(v.activate(Action::ViewHistory));
    assert!(v.history.as_ref().unwrap().calendar.is_some());
    api.run(&mut v);
    render(&mut v, Lang::En);
    assert!(
        v.frame
            .as_ref()
            .unwrap()
            .rect_of("Inbox calendar")
            .is_some()
    );
    assert!(api.pages.borrow().is_empty());
    assert!(v.back_in_inbox());
    assert!(v.at_inbox_root());
    assert_eq!(total(v.rows.as_ref().unwrap().total), pending);
    assert!(v.activate(Action::ViewHistory));
    api.run(&mut v);
    let day = v.history.as_ref().unwrap().today;
    assert!(v.navigate(Move::Pick(Control::Day(day))));
    assert!(v.at_inbox_root());
    assert_eq!(total(v.rows.as_ref().unwrap().total), pending);
    render(&mut v, Lang::En);
    assert!(v.frame.as_ref().unwrap().rect_of("Inbox date").is_some());
    assert!(
        v.controls()
            .iter()
            .any(|(_, name, _, enabled)| *enabled && name.starts_with("Today, "))
    );
}

#[test]
fn calendar_offers_go_to_today_by_selected_date_and_displayed_month() {
    use winit::keyboard::{Key as Input, ModifiersState, NamedKey};
    let _theme = crate::tests::lock_theme();
    let mut api = Archive::new();
    api.add(day(12, 15), 1, 0);
    api.add(day(11, 19), 1, 0);
    let mut doc = koru_core::WorkspaceDoc::create(koru_core::WorkspaceId::new(), "Queue").unwrap();
    for lang in [Lang::En, Lang::Ar] {
        let mut v = open(&api);
        assert!(v.navigate(Move::Calendar));
        render(&mut v, lang);
        let target = Action::History(Move::Today);
        assert!(!v.controls.iter().any(|(_, a)| *a == target));
        // Navigating within today's month doesn't change the selected Inbox day.
        v.calendar_focus(day(12, 15));
        render(&mut v, lang);
        assert!(!v.controls.iter().any(|(_, a)| *a == target));
        assert!(v.navigate(Move::Pick(Control::Previous)));
        api.run(&mut v);
        render(&mut v, lang);
        let (key, _, rect, _) = v
            .controls()
            .into_iter()
            .find(|(_, label, _, _)| label == koru_i18n::t(lang, koru_i18n::Key::QueueGoToToday))
            .unwrap();
        let footer = v
            .frame
            .as_ref()
            .unwrap()
            .rect_of("Calendar footer")
            .unwrap();
        assert!(rect.w < footer.w / 2.);
        assert_eq!(
            rect.x + rect.w / 2. < footer.x + footer.w / 2.,
            lang.is_rtl()
        );
        assert!(v.accessible_action(key, accesskit::Action::Focus));
        assert!(v.key(
            &mut doc,
            &Input::Named(NamedKey::Enter),
            None,
            ModifiersState::empty()
        ));
        assert!(v.at_inbox_root());

        let mut v = open(&api);
        v.navigate(Move::Calendar);
        assert!(v.navigate(Move::Pick(Control::Day(day(12, 15)))));
        api.run(&mut v);
        v.navigate(Move::Calendar);
        api.run(&mut v);
        // The link remains useful on another date in today's month.
        render(&mut v, lang);
        assert!(v.controls.iter().any(|(_, a)| *a == target));
        assert!(v.navigate(Move::Pick(Control::Day(day(12, 16)))));
        assert!(v.at_inbox_root());
    }
}

#[test]
fn history_is_read_only_counts_are_independent_and_left_days_are_discarded() {
    let _theme = crate::tests::lock_theme();
    let mut api = Archive::new();
    api.add(day(12, 16), 6, 3);
    api.add(day(12, 15), 3, 2);
    let mut v = open(&api);
    assert_eq!(counts(&v), (6, 3));
    assert!(v.history.as_ref().unwrap().cleared.page.is_none());
    assert_eq!(api.pages.borrow().as_slice(), [HistorySection::Handled]);
    assert!(v.navigate(Move::Expand));
    api.run(&mut v);
    assert_eq!(counts(&v), (6, 3));
    let ids = v
        .history
        .as_ref()
        .unwrap()
        .cleared
        .page
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|r| r.row.first.order.id)
        .collect::<HashSet<_>>();
    assert_eq!(ids.len(), 3);
    assert_eq!(total(v.rows.as_ref().unwrap().total), 0);
    for (id, body) in [
        (CardId::Question(uuid(1)), "Tuesday"),
        (CardId::Result(uuid(8)), "The full result"),
    ] {
        assert!(v.navigate(Move::Read(id)));
        api.run(&mut v);
        render(&mut v, Lang::En);
        assert!(v.controls().iter().any(|(_, s, _, _)| s.contains(body)));
        assert!(
            v.controls
                .iter()
                .all(|(_, a)| matches!(a, Action::History(Move::Back | Move::Thread)))
        );
        assert!(!v.activate(Action::Done));
        assert!(v.navigate(Move::Thread));
        assert!(matches!(v.take_target(), Some(Target::Thread(..))));
        v.navigate(Move::Back);
    }
    assert!(v.navigate(Move::Calendar));
    for lang in Lang::ALL {
        v.set_viewport(340., 650.);
        render(&mut v, lang);
    }
    let old = v
        .controls()
        .into_iter()
        .find(|(_, _, _, enabled)| *enabled)
        .unwrap()
        .0;
    assert!(!v.navigate(Move::Pick(Control::Day(day(12, 14)))));
    assert!(v.navigate(Move::Pick(Control::Day(day(12, 15)))));
    api.run(&mut v);
    assert_eq!(counts(&v), (3, 2));
    assert!(!v.history.as_ref().unwrap().expanded);
    render(&mut v, Lang::En);
    assert!(!v.accessible_action(old, accesskit::Action::Click));
    v.navigate(Move::Expand);
    let late = v
        .history
        .as_ref()
        .unwrap()
        .ask(v.scope, v.epoch, api.version, &v.zone);
    let epoch = v.epoch;
    v.navigate(Move::Today);
    v.receive(Reply::History(v.scope, epoch, api.version, late.run(&api)));
    assert!(v.at_inbox_root());
    assert_eq!(v.session.borrow().answered, 17);
}
#[test]
fn a_thousand_clears_page_without_evicting_handled_or_duplicating_rows() {
    let mut api = Archive::new();
    api.add(day(12, 16), 6, 1000);
    let mut v = open(&api);
    assert_eq!(counts(&v), (6, 1000));
    v.navigate(Move::Expand);
    let mut seen = HashSet::new();
    for _ in 0..20 {
        api.run(&mut v);
        let h = v.history.as_ref().unwrap();
        assert_eq!(h.handled.page.as_ref().unwrap().rows.len(), 6);
        for r in &h.cleared.page.as_ref().unwrap().rows {
            assert!(seen.insert(r.row.first.order.id));
        }
        v.navigate(Move::Page(HistorySection::Cleared, true));
    }
    assert_eq!(seen.len(), 1000);
    assert!(v.navigate(Move::Page(HistorySection::Cleared, false)));
    api.run(&mut v);
    assert_eq!(
        api.pages
            .borrow()
            .iter()
            .filter(|s| **s == HistorySection::Handled)
            .count(),
        1
    );
}
#[test]
fn empty_history_is_distinct_from_a_failed_read_and_from_an_empty_today() {
    let _theme = crate::tests::lock_theme();
    let mut api = Archive::new();
    let mut v = open(&api);
    render(&mut v, Lang::En);
    assert!(
        v.controls()
            .iter()
            .any(|(_, s, _, _)| s == "No history yet")
    );
    assert!(v.navigate(Move::Calendar));
    assert!(v.navigate(Move::Back));
    v.receive(Reply::History(
        v.scope,
        v.epoch,
        api.version,
        Err(Fault::Refused),
    ));
    render(&mut v, Lang::En);
    assert!(
        !v.controls()
            .iter()
            .any(|(_, s, _, _)| s == "No history yet")
    );
    assert!(v.controls.iter().any(|(_, a)| *a == Action::Reload));
    api.add(day(8, 7), 0, 1);
    let mut v = open(&api);
    assert_eq!(counts(&v), (0, 0));
    v.navigate(Move::Calendar);
    assert!(!v.navigate(Move::Pick(Control::Next)));
    assert!(v.navigate(Move::Pick(Control::Previous)));
    api.run(&mut v);
    assert_eq!(v.history.as_ref().unwrap().calendar, Some(day(8, 7)));
    assert!(!v.navigate(Move::Pick(Control::Previous)));
    assert!(v.navigate(Move::Pick(Control::Next)));
    api.run(&mut v);
    assert!(v.navigate(Move::Pick(Control::Day(day(12, 16)))));
    assert!(!v.navigate(Move::Pick(Control::Day(day(12, 17)))));
}
#[test]
fn only_a_conversation_reply_moves_the_last_cleared_day() {
    let mut api = Archive::new();
    let monday = day(12, 14);
    api.add(monday, 0, 1);
    let mut v = open(&api);
    v.navigate(Move::Calendar);
    assert!(v.navigate(Move::Pick(Control::Day(monday))));
    api.run(&mut v);
    assert_eq!(counts(&v), (0, 1));
    // A late card send leaves the durable outcome unchanged.
    v.history.as_mut().unwrap().refresh();
    api.run(&mut v);
    assert_eq!(counts(&v), (0, 1));
    api.items[0] = entry(1, day(12, 15), HistoryOutcome::Replied);
    v.history.as_mut().unwrap().refresh();
    api.run(&mut v);
    assert!(v.dirty);
    api.run(&mut v);
    v.navigate(Move::Calendar);
    assert!(!v.navigate(Move::Pick(Control::Day(monday))));
    assert!(v.navigate(Move::Pick(Control::Day(day(12, 15)))));
    api.run(&mut v);
    assert_eq!(counts(&v), (1, 0));
}
