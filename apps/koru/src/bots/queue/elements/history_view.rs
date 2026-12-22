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
    pub(super) fn dated_heading(
        &mut self,
        title: El,
        day: chrono::NaiveDate,
        today: chrono::NaiveDate,
        action: Action,
    ) -> El {
        let l = self.lang;
        let parts = DateTimeParts {
            year: day.year(),
            month: day.month() as u8,
            day: day.day() as u8,
            hour: 0,
            minute: 0,
            second: 0,
        };
        let long = if day == today {
            koru_i18n::time::date_today(l, parts)
        } else {
            koru_i18n::time::date_long(l, parts)
        };
        let label = if day == today {
            long.clone()
        } else if day.year() != today.year() {
            koru_i18n::time::absolute_date(l, parts, true)
        } else if self.width < 480. {
            koru_i18n::time::absolute_date(l, parts, false)
        } else {
            long.clone()
        };
        let open = self
            .view
            .history
            .as_ref()
            .is_some_and(|h| h.calendar.is_some());
        let title_width = (self.width * 0.4).min(245.);
        // Reserve the separator, chevron and gutters before measuring the
        // date. A translated Inbox title and month can both be long.
        let chrome = px(Space::S4)
            + IconSize::S.px(FrameCx::root().profile)
            + 3. * px(Space::S1_5)
            + 2. * px(Space::S1);
        let date_width = (self.width - title_width - chrome).clamp(1., 250.);
        let date = self
            .nav_action(
                action,
                long,
                vec![
                    text(label)
                        .role(roles::UI)
                        .ink(Ink::Secondary)
                        .truncate()
                        .max_w(Length::Runtime(date_width, "Inbox date width")),
                    icon(
                        if open {
                            icons::CARET_UP
                        } else {
                            icons::CARET_DOWN
                        },
                        IconSize::S,
                    )
                    .decorative()
                    .ink(Ink::Secondary),
                ],
            )
            .named("Inbox date")
            .pad_x(Space::S1);
        across(
            l,
            "Dated Inbox",
            vec![
                title.max_w(Length::Runtime(title_width, "Inbox title width")),
                text("–").role(roles::UI).ink(Ink::Secondary),
                date,
            ],
        )
        .gap(Space::S1_5)
        .items_center()
    }

    pub(super) fn calendar_grid(&mut self) -> El {
        let v = self.view;
        let control = |a| match a {
            Some(Action::History(Move::Pick(c))) => Some(c),
            _ => None,
        };
        let days = match v.history.as_ref().and_then(|h| h.grid(&v.zone)) {
            Some(grid) => {
                grid.elements(self.lang, control(v.focus), control(v.hot), |c: Control| {
                    self.id(Action::History(Move::Pick(c)))
                })
            }
            None => note(t(self.lang, BotsLoading)),
        };
        let mut picker = col("Inbox calendar").child(days);
        if v.history.as_ref().is_some_and(History::offers_today) {
            let label = t(self.lang, QueueGoToToday);
            let link = self
                .nav_action(
                    Action::History(Move::Today),
                    label.into(),
                    vec![text(label).role(roles::ROW).ink(Ink::Accent)],
                )
                .named("Go to today")
                .pad_x(Space::S2);
            picker = picker.child(across(self.lang, "Calendar footer", vec![spacer(), link]));
        }
        picker
    }

    fn history_section(&mut self, kind: HistorySection, section: &Section) -> El {
        let l = self.lang;
        let mut list = col("History section");
        let Some(page) = &section.page else {
            return list.child(note(t(l, BotsLoading)));
        };
        for row in &page.rows {
            let a = row.row.first;
            let (source, face) = self.source(a);
            let title = if row.row.title.trim().is_empty() {
                &row.row.preview
            } else {
                &row.row.title
            };
            let mark = self.small_avatar(a.thread, a.room, &source, face);
            let time = self.view.zone.wall_of(row.at_ms).format("%H:%M");
            let status = if kind == HistorySection::Cleared {
                time.to_string()
            } else {
                format!("{} · {time}", t(l, outcome(row.outcome)))
            };
            list = list.child(self.quiet_row(
                Action::History(Move::Read(a.order.id)),
                mark,
                title,
                &source,
                &status,
                false,
            ));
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
        let title = page_title(w(QueueInbox))
            .id(Id::surface("waiting", "history-heading"))
            .semantics(Role::Heading)
            .name_text(w(QueueInbox));
        let heading = self.dated_heading(title, h.day, h.today, Action::History(Move::Calendar));
        let live = self.nav_action(
            Action::History(Move::Back),
            w(QueueBackInbox).into(),
            vec![
                icon(
                    if l.is_rtl() {
                        icons::ARROW_RIGHT
                    } else {
                        icons::ARROW_LEFT
                    },
                    IconSize::S,
                )
                .decorative()
                .ink(Ink::Secondary),
                text(w(QueueBackInbox))
                    .role(roles::ROW)
                    .ink(Ink::Secondary)
                    .truncate(),
            ],
        );
        body = if self.width >= 745. {
            body.child(across(
                l,
                "Inbox history header",
                vec![heading.fill(), live],
            ))
        } else {
            body.child(heading).child(live)
        };
        if h.any() == Some(false) {
            return body
                .child(
                    note(w(QueueHistoryEmpty))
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
        if n > 0 {
            let label = format!("{} · {}", w(QueueHandled), number(l, n));
            body = body.child(
                col("Handled items")
                    .gap(Space::S1)
                    .child(
                        text(label.clone())
                            .role(roles::UI)
                            .ink(Ink::Secondary)
                            .id(Id::surface("waiting", "history-handled"))
                            .semantics(Role::Heading)
                            .name_text(label),
                    )
                    .child(self.history_section(HistorySection::Handled, &h.handled)),
            );
        }
        if counts.cleared > 0 {
            let label = format!("{} · {}", w(QueueDismissed), number(l, counts.cleared));
            let expand = self.nav_action(
                Action::History(Move::Expand),
                label.clone(),
                vec![
                    text(label).role(roles::UI).ink(Ink::Secondary),
                    icon(
                        if h.expanded {
                            icons::CARET_UP
                        } else {
                            icons::CARET_DOWN
                        },
                        IconSize::S,
                    )
                    .decorative()
                    .ink(Ink::Secondary),
                ],
            );
            let mut cleared = col("Cleared items").gap(Space::S1).child(expand);
            if h.expanded {
                cleared = cleared.child(self.history_section(HistorySection::Cleared, &h.cleared));
            }
            body = body.child(cleared);
        } else if n == 0 {
            body = body.child(note(w(QueueNothing)));
        }
        body
    }
}
