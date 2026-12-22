// SPDX-License-Identifier: MPL-2.0
//! Read-only day navigation. The worker receives civil-day boundaries
//! calculated by the host and returns one coherent revision.
use super::*;
use chrono::{Datelike, NaiveDate as Day};
use koru_time_zone::ZoneRules;
use koru_ui::{
    date_grid::{Calendar, Control, DateGrid, Options},
    dates,
};
use worker::Service;

#[cfg(test)]
mod tests;

type Page = HistoryPage<thread::Question>;
type Entry = HistoryRow<thread::Question>;
use HistorySection::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Move {
    Back,
    Today,
    Calendar,
    Pick(Control),
    Expand,
    Page(HistorySection, bool),
    Read(CardId),
    Thread,
}

pub(super) fn local_day(zone: &impl ZoneRules) -> Day {
    zone.wall_of(chrono::Utc::now().timestamp_millis()).date()
}

fn midnight(zone: &impl ZoneRules, day: Day) -> i64 {
    zone.instant_of(day.and_time(chrono::NaiveTime::MIN))
}

fn month_boundaries(zone: &impl ZoneRules, month: Day) -> Vec<i64> {
    let start = dates::month_start(month);
    (0..=dates::days_in_month(start))
        .map(|i| midnight(zone, dates::shift_days(start, i.into())))
        .collect()
}

pub(super) struct Ask {
    pub scope: Scope,
    pub epoch: u64,
    pub stamp: Stamp,
    start_ms: i64,
    end_ms: i64,
    boundaries: Option<Vec<i64>>,
    sections: Vec<(HistorySection, Option<HistoryCursor>)>,
    detail: Option<Address>,
}

#[derive(Default)]
pub(super) struct Data {
    month: Option<HistoryMonth>,
    pages: Vec<(HistorySection, Page)>,
    text: Option<String>,
}

impl Ask {
    pub fn run(self, api: &impl Service) -> Result<Data, Fault> {
        let workspace = self.scope.workspace;
        let mut data = Data::default();
        if let Some(boundaries_ms) = self.boundaries {
            let len = boundaries_ms.len();
            let routine::Response::HistoryDays { month } =
                api.routine(&routine::Command::HistoryDays(HistoryDays {
                    include_global: self.stamp.membership.is_some(),
                    workspace,
                    boundaries_ms,
                }))?
            else {
                return Err(Fault::Refused);
            };
            if month.stamp != self.stamp {
                return Err(Fault::Stale);
            }
            if month.days.len() + 1 != len {
                return Err(Fault::Refused);
            }
            data.month = Some(month);
        }
        for (section, cursor) in self.sections {
            let routine::Response::Handled { page } = api.routine(&routine::Command::Handled(
                koru_ai_core::bots::queue::Handled {
                    include_global: self.stamp.membership.is_some(),
                    workspace,
                    start_ms: self.start_ms,
                    end_ms: self.end_ms,
                    section,
                    cursor,
                },
            ))?
            else {
                return Err(Fault::Refused);
            };
            if page.stamp != self.stamp
                || page
                    .next
                    .is_some_and(|n| n.stamp != self.stamp || Some(n) == cursor)
            {
                return Err(Fault::Stale);
            }
            let mut ids = HashSet::new();
            if page.rows.iter().any(|r| {
                !ids.insert(r.row.first.order.id)
                    || !(self.start_ms..self.end_ms).contains(&r.at_ms)
                    || (r.outcome == HistoryOutcome::Cleared) != (section == Cleared)
            }) {
                return Err(Fault::Refused);
            }
            data.pages.push((section, page));
        }
        if let Some(address) = self.detail {
            data.text = Some(Read::result_text(api, address)?);
        }
        Ok(data)
    }
}

#[derive(Default)]
pub(super) struct Section {
    pub page: Option<Page>,
    // First page has no cursor. The stack holds the start of each later page.
    cursors: Vec<HistoryCursor>,
}
impl Section {
    pub fn previous(&self) -> bool {
        !self.cursors.is_empty()
    }
    fn turn(&mut self, forward: bool) -> bool {
        if forward {
            let Some(next) = self.page.as_ref().and_then(|p| p.next) else {
                return false;
            };
            self.cursors.push(next);
        } else if self.cursors.pop().is_none() {
            return false;
        }
        self.page = None;
        true
    }
}

pub(super) struct History {
    pub day: Day,
    pub today: Day,
    pub calendar: Option<Day>,
    pub from_live: bool,
    month: Option<HistoryMonth>,
    pub handled: Section,
    pub cleared: Section,
    pub expanded: bool,
    open: Option<CardId>,
    pub text: Option<String>,
}

impl History {
    pub fn new(day: Day) -> Self {
        Self {
            day,
            today: day,
            calendar: None,
            from_live: false,
            month: None,
            handled: Section::default(),
            cleared: Section::default(),
            expanded: false,
            open: None,
            text: None,
        }
    }
    pub fn refresh(&mut self) {
        self.month = None;
        self.handled = Section::default();
        self.cleared = Section::default();
        self.open = None;
        self.text = None;
    }
    pub fn rollover(&mut self, zone: &impl ZoneRules) -> bool {
        self.at(local_day(zone))
    }
    fn at(&mut self, now: Day) -> bool {
        if self.today == now {
            return false;
        }
        if self.day == self.today || self.day > now {
            self.day = now;
        }
        self.calendar = self.from_live.then_some(now);
        self.today = now;
        self.refresh();
        true
    }
    fn choose(&mut self, day: Day) {
        let today = self.today;
        *self = Self::new(day);
        self.today = today;
    }
    pub fn any(&self) -> Option<bool> {
        self.month.as_ref().map(|m| m.any)
    }
    pub fn entry(&self, id: CardId) -> Option<&Entry> {
        self.handled
            .page
            .iter()
            .chain(self.cleared.page.iter().filter(|_| self.expanded))
            .flat_map(|p| p.rows.iter())
            .find(|r| r.row.first.order.id == id)
    }
    pub fn opened(&self) -> Option<&Entry> {
        self.entry(self.open?)
    }
    fn detail(&self) -> Option<Address> {
        self.opened()
            .map(|e| e.row.first)
            .filter(|a| matches!(a.order.id, CardId::Result(_)))
    }
    pub fn ask(&self, scope: Scope, epoch: u64, stamp: Stamp, zone: &impl ZoneRules) -> Ask {
        let sections = [(Handled, &self.handled), (Cleared, &self.cleared)]
            .into_iter()
            .filter(|(s, p)| {
                !self.from_live && p.page.is_none() && (*s == Handled || self.expanded)
            })
            .map(|(s, p)| (s, p.cursors.last().copied()))
            .collect();
        Ask {
            scope,
            epoch,
            stamp,
            start_ms: midnight(zone, self.day),
            end_ms: midnight(zone, dates::shift_days(self.day, 1)),
            sections,
            boundaries: self
                .month
                .is_none()
                .then(|| month_boundaries(zone, self.calendar.unwrap_or(self.day))),
            detail: self.detail().filter(|_| self.text.is_none()),
        }
    }
    pub fn grid(&self, zone: &impl ZoneRules) -> Option<Calendar> {
        let month = self.month.as_ref()?;
        let active = self.calendar?;
        let mut days = std::collections::BTreeSet::from([self.today]);
        for (i, has) in month.days.iter().enumerate() {
            if *has && let Some(day) = active.with_day(i as u32 + 1) {
                days.insert(day);
            }
        }
        for instant in [month.before_ms, month.after_ms].into_iter().flatten() {
            days.insert(zone.wall_of(instant).date());
        }
        Some(
            DateGrid::bare(active)
                .with_options(Options {
                    earliest: days.first().copied(),
                    latest: Some(self.today),
                    days: Some(days),
                    arrows: true,
                })
                .with_day_markers(self.day, self.today),
        )
    }

    pub fn offers_today(&self) -> bool {
        self.calendar.is_some_and(|cursor| {
            self.day != self.today || dates::month_start(cursor) != dates::month_start(self.today)
        })
    }
}

impl QueueView {
    pub(super) fn history_received(&mut self, data: Data) {
        let Some(h) = &mut self.history else { return };
        if let Some(month) = data.month {
            h.month = Some(month);
        }
        for (section, page) in data.pages {
            let target = match section {
                Handled => &mut h.handled,
                Cleared => &mut h.cleared,
            };
            target.page = Some(page);
        }
        if let Some(text) = data.text {
            h.text = Some(text);
        }
        if let (Some(a), Some(b)) = (&h.handled.page, &h.cleared.page)
            && a.counts != b.counts
        {
            h.refresh();
            self.fail(Fault::Stale);
            return;
        }
        // Re-evaluate a past day after an intentional conversation reply
        // moves its last cleared item to a different day.
        if h.day != h.today
            && h.handled
                .page
                .as_ref()
                .is_some_and(|p| p.counts == HistoryCounts::default())
        {
            h.choose(h.today);
            self.invalidate_read();
            return;
        }
        if let Some(cursor) = h.calendar
            && h.grid(&self.zone).is_some_and(|g| !g.enabled(cursor))
        {
            h.calendar = None;
            h.month = None;
            self.focus = Some(Action::History(Move::Calendar));
            self.invalidate_read();
        }
    }

    fn history_change(&mut self, focus: Move, read: bool) {
        self.opening += 1;
        self.scroll = 0.;
        self.focus = Some(Action::History(focus));
        if read {
            self.invalidate_read()
        } else {
            self.reset_controls()
        }
    }

    pub(super) fn pick_inbox_date(&mut self) -> bool {
        if !self.view_history() {
            return false;
        }
        let h = self.history.as_mut().unwrap();
        h.from_live = true;
        h.calendar = Some(h.today);
        self.focus = Some(Action::History(Move::Pick(Control::Day(h.today))));
        true
    }

    pub(super) fn view_history(&mut self) -> bool {
        if !self.supports_history()
            || self.current.is_some()
            || self.rows.is_none()
            || self.pending.is_some()
            || self.seek.is_some()
        {
            return false;
        }
        self.history = Some(History::new(local_day(&self.zone)));
        self.history_change(Move::Back, true);
        true
    }

    pub(super) fn calendar_focus(&mut self, day: Day) {
        let Some(h) = &mut self.history else { return };
        let Some(cursor) = h.calendar else { return };
        let changed = dates::month_start(cursor) != dates::month_start(day);
        h.calendar = Some(day);
        if changed {
            h.month = None;
        }
        self.history_change(Move::Pick(Control::Day(day)), changed);
    }

    pub(super) fn navigate(&mut self, m: Move) -> bool {
        let Some(h) = &mut self.history else {
            return false;
        };
        match m {
            Move::Back | Move::Calendar if h.from_live => self.return_to_live_inbox(),
            Move::Back | Move::Calendar if h.calendar.is_some() => {
                let changed =
                    dates::month_start(h.calendar.take().unwrap()) != dates::month_start(h.day);
                if changed {
                    h.month = None;
                }
                self.history_change(Move::Calendar, changed);
            }
            Move::Back if h.open.is_some() => {
                let id = h.open.take().unwrap();
                h.text = None;
                self.epoch += 1;
                self.history_change(Move::Read(id), false);
            }
            Move::Back | Move::Today => self.return_to_live_inbox(),
            Move::Calendar => {
                if h.open.is_some() {
                    return false;
                }
                let day = h.day;
                h.calendar = Some(day);
                self.calendar_focus(day);
            }
            Move::Pick(control) => {
                let Some(day) = h.grid(&self.zone).and_then(|g| g.target(control)) else {
                    return false;
                };
                if control == Control::Day(h.today) {
                    self.return_to_live_inbox();
                } else if matches!(control, Control::Day(_)) {
                    h.choose(day);
                    self.history_change(Move::Calendar, true);
                } else {
                    self.calendar_focus(day);
                }
            }
            Move::Expand => {
                h.expanded = !h.expanded;
                let read = h.expanded && h.cleared.page.is_none();
                self.history_change(Move::Expand, read);
            }
            Move::Page(section, forward) => {
                let pages = match section {
                    Handled => &mut h.handled,
                    Cleared if h.expanded => &mut h.cleared,
                    _ => return false,
                };
                if !pages.turn(forward) {
                    return false;
                }
                self.history_change(Move::Page(section, !forward), true);
            }
            Move::Read(id) => {
                if h.entry(id).is_none() {
                    return false;
                }
                h.open = Some(id);
                h.text = None;
                let read = h.detail().is_some();
                self.history_change(Move::Back, read);
            }
            Move::Thread => {
                let Some(a) = h.opened().map(|e| e.row.first) else {
                    return false;
                };
                let chat = ChatId::from_uuid(a.thread);
                self.target = Some(if a.room {
                    Target::Room(chat)
                } else if let Some(bot) = self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.bots.iter().find(|b| Some(b.id.as_uuid()) == a.bot))
                {
                    Target::Thread(bot.clone().into(), chat)
                } else {
                    return false;
                });
            }
        }
        true
    }

    fn return_to_live_inbox(&mut self) {
        self.history = None;
        self.opening += 1;
        self.focus = Some(Action::ViewHistory);
        self.scroll = 0.;
        self.invalidate_read();
    }
}
