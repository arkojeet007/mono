// SPDX-License-Identifier: MPL-2.0
//! History has its own action vocabulary. No mutable card controls are
//! constructed, including when a receipt from a previous card arrives.
use super::*;
use history::{History, Move, Section};
use koru_ui::date_grid::Control;

fn outcome(outcome: HistoryOutcome) -> Key {
    match outcome {
        HistoryOutcome::Answered => QueueAnswered,
        HistoryOutcome::Approved => QueueApproved,
        HistoryOutcome::Declined => QueueDeclined,
        HistoryOutcome::Replied => QueueReplied,
        HistoryOutcome::Done => QueueMarkedDone,
        HistoryOutcome::Cleared => QueueDismissed,
    }
}

fn question_text(question: &thread::Question) -> String {
    use thread::{Answer, Prompt, QuestionAnswerValue::*};
    match &question.prompt {
        Prompt::Approval {
            summary, detail, ..
        } => std::iter::once(summary.clone())
            .chain(detail.clone())
            .collect::<Vec<_>>()
            .join("\n"),
        Prompt::Questions { questions, .. } => {
            let answers = match &question.answer {
                Some(Answer::Questions {
                    answers: Some(answers),
                }) => answers.as_slice(),
                _ => &[],
            };
            questions
                .iter()
                .map(|q| {
                    let answer = answers.iter().find(|a| a.question_id == q.id);
                    match answer.map(|a| &a.value) {
                        Some(Text { text: s } | Option { label: s }) if !q.secret => {
                            format!("{}\n{s}", q.question)
                        }
                        _ => q.question.clone(),
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        }
    }
}

impl Page<'_> {
    fn history_section(&mut self, kind: HistorySection, section: &Section) -> El {
        let l = self.lang;
        let mut list = col("History section").gap(Space::S2);
        let Some(page) = &section.page else {
            return list.child(note(t(l, BotsLoading)));
        };
        for row in &page.rows {
            let a = row.row.first;
            let source = self.source(a).0;
            let label = if row.row.title.trim().is_empty() {
                &row.row.preview
            } else {
                &row.row.title
            };
            let when = date(l, &self.view.zone, row.at_ms);
            let choice = Action::History(Move::Read(a.order.id));
            let label = format!(
                "{source} · {label}\n{} · {when}",
                t(l, outcome(row.outcome))
            );
            list = list.child(self.button(choice, label));
        }
        let mut actions = vec![];
        if section.previous() {
            actions.push((
                Action::History(Move::Page(kind, false)),
                t(l, QueueEarlier).into(),
            ));
        }
        if page.next.is_some() {
            actions.push((
                Action::History(Move::Page(kind, true)),
                t(l, QueueLater).into(),
            ));
        }
        if !actions.is_empty() {
            list = list.child(self.actions("History pages", actions));
        }
        list
    }

    pub(super) fn history(&mut self, h: &History) -> El {
        let l = self.lang;
        let w = |k| t(l, k);
        let v = self.view;
        let mut body = col("Queue history").gap(Space::S3);
        let back = (Action::History(Move::Back), w(Back).to_owned());
        if v.problem.is_some() {
            return body.child(self.button(back.0, back.1));
        }
        if let Some(entry) = h.opened() {
            let a = entry.row.first;
            let name = &entry.row.title;
            let mut links = vec![back];
            if a.room
                || v.snapshot
                    .as_ref()
                    .is_some_and(|s| s.bots.iter().any(|b| Some(b.id.as_uuid()) == a.bot))
            {
                links.push((
                    Action::History(Move::Thread),
                    w(BotsReviewBackToThread).into(),
                ));
            }
            let detail = if let Some(q) = &entry.question {
                question_text(q)
            } else if matches!(a.order.id, CardId::Result(_)) {
                h.text.clone().unwrap_or_else(|| w(BotsLoading).into())
            } else {
                entry.row.preview.clone()
            };
            let heading = format!(
                "{} · {} · {}",
                self.source(a).0,
                name,
                w(outcome(entry.outcome))
            );
            return body
                .child(self.actions("Read-only navigation", links))
                .child(
                    page_title(heading.clone())
                        .id(Id::surface("waiting", "history-title"))
                        .semantics(Role::Heading)
                        .name_text(heading),
                )
                .child(note(date(l, &v.zone, entry.at_ms)))
                .child(
                    text(detail.clone())
                        .role(roles::UI)
                        .wrap()
                        .id(Id::surface("waiting", "history-text"))
                        .name_text(detail),
                );
        }
        let day = h.day;
        let date = koru_i18n::time::date_long(
            l,
            DateTimeParts {
                year: day.year(),
                month: day.month() as u8,
                day: day.day() as u8,
                hour: 0,
                minute: 0,
                second: 0,
            },
        );
        let mut navigation = vec![back];
        if h.any() == Some(true) {
            navigation.push((
                Action::History(Move::Calendar),
                format!("{date} {}", if h.calendar.is_some() { "⌃" } else { "⌄" }),
            ));
        }
        if day != h.today || h.calendar.is_some_and(|d| d != h.today) {
            navigation.push((Action::History(Move::Today), w(A11yTaskBucketToday).into()));
        }
        navigation.push((Action::History(Move::Return), w(QueueBackChat).into()));
        body = body.child(self.actions("History navigation", navigation));
        if h.calendar.is_some() {
            if let Some(grid) = h.grid(&v.zone) {
                let control = |a| match a {
                    Some(Action::History(Move::Pick(c))) => Some(c),
                    _ => None,
                };
                body = body.child(grid.elements(
                    l,
                    control(v.focus),
                    control(v.hot),
                    |c: Control| self.id(Action::History(Move::Pick(c))),
                ));
            } else {
                body = body.child(note(w(BotsLoading)));
            }
            return body;
        }
        if h.any() == Some(false) {
            return body
                .child(
                    page_title(w(QueueHistoryEmpty))
                        .id(Id::surface("waiting", "history-empty"))
                        .semantics(Role::Heading)
                        .name_text(w(QueueHistoryEmpty)),
                )
                .child(note(w(QueueHistoryHelp)));
        }
        let Some(counts) = h
            .handled
            .page
            .as_ref()
            .or(h.cleared.page.as_ref())
            .map(|p| p.counts)
        else {
            return body.child(note(w(BotsLoading)));
        };
        let n = counts.answered + counts.approved + counts.declined + counts.done + counts.replied;
        let summary = [
            (QueueAnswered, counts.answered),
            (QueueApproved, counts.approved),
            (QueueDeclined, counts.declined),
            (QueueMarkedDone, counts.done),
            (QueueReplied, counts.replied),
            (QueueDismissed, counts.cleared),
        ]
        .into_iter()
        .filter(|(_, count)| *count != 0)
        .map(|(key, count)| format!("{} {}", number(l, count), w(key)))
        .collect::<Vec<_>>()
        .join(" · ");
        let heading = if h.day == h.today {
            w(A11yTaskBucketToday).to_owned()
        } else {
            date
        };
        let handled = format!("{} · {}", w(QueueHandled), number(l, n));
        body = body
            .child(
                page_title(heading.clone())
                    .id(Id::surface("waiting", "history-heading"))
                    .semantics(Role::Heading)
                    .name_text(heading),
            )
            .child(
                note(summary.clone())
                    .id(Id::surface("waiting", "history-summary"))
                    .name_text(summary),
            )
            .child(
                title(handled.clone())
                    .id(Id::surface("waiting", "history-handled"))
                    .semantics(Role::Heading)
                    .name_text(handled),
            )
            .child(self.history_section(HistorySection::Handled, &h.handled));
        let label = format!(
            "{} · {} {}",
            w(QueueDismissed),
            number(l, counts.cleared),
            if h.expanded { "⌃" } else { "⌄" }
        );
        body = body.child(self.button(Action::History(Move::Expand), label));
        if h.expanded {
            body = body.child(self.history_section(HistorySection::Cleared, &h.cleared));
        }
        body
    }
}
