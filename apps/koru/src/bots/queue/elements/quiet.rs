// SPDX-License-Identifier: MPL-2.0
//! One workspace Inbox. Only waiting cards participate in Review.
use super::*;
use crate::bots::roster::BOT_ROW_STATES;
use koru_draw::{
    el::{Look, StateRecipe},
    theme::FontWeight,
};
use threads::State;

pub(super) const SMALL_FACE: Metric = Metric::new("INBOX_FACE", 22.);

// The row owns the fill. Each hit target keeps its own keyboard focus ring.
pub(super) static RESULT_TARGET: StateRecipe = StateRecipe {
    hover: Look::NONE,
    pressed: Look::NONE,
    ..BOT_ROW_STATES
};
static RESULT_ROW: StateRecipe = StateRecipe {
    focus: None,
    ..BOT_ROW_STATES
};

impl Page<'_> {
    // Put the hover menu in the outer margin when space permits. The status
    // stays aligned with Review and never moves when the pointer enters.
    fn room_for_menu(&self) -> bool {
        self.view.viewport.0 >= self.width + 2. * px(Space::S8) + 2. * px(Space::S4)
    }

    fn with_menu_space(&self, child: El) -> El {
        if !self.room_for_menu() {
            child
        } else if self.lang.is_rtl() {
            child.pad_start(Space::S8)
        } else {
            child.pad_end(Space::S8)
        }
    }

    fn section_heading(&mut self, key: Key, count: u64) -> El {
        let l = self.lang;
        let mut parts = vec![
            text(t(l, key))
                .role(roles::UI)
                .ink(Ink::Secondary)
                .weight(FontWeight::Medium)
                .truncate()
                .fill()
                .id(Id::model(key as u128, "inbox-heading"))
                .semantics(Role::Heading)
                .name(key),
        ];
        if count > 0 {
            let review = fill(t(l, QueueGo), &[&number(l, count)]);
            let arrow = if l.is_rtl() {
                icons::ARROW_LEFT
            } else {
                icons::ARROW_RIGHT
            };
            parts.push(self.nav_action(
                Action::Start,
                review.clone(),
                vec![
                    text(review)
                        .role(roles::ROW)
                        .weight(FontWeight::Regular)
                        .ink(Ink::Accent)
                        .truncate()
                        .max_w(Length::Runtime(self.width * 0.45, "review label")),
                    icon(arrow, IconSize::S).decorative().ink(Ink::Accent),
                ],
            ));
        }
        across(l, "Inbox section", parts).min_h(Metric::new("INBOX_SECTION", 30.))
    }

    pub(super) fn sections(&mut self, mut body: El, rows: &Rows) -> El {
        let v = self.view;
        if self.room_for_menu() {
            body = body.w(Length::Runtime(
                self.width + 2. * px(Space::S8),
                "Inbox with margins",
            ));
            body = if self.lang.is_rtl() {
                body.pad_end(Space::S8)
            } else {
                body.pad_start(Space::S8)
            };
        }
        let header = self.list_header();
        body = body.child(self.with_menu_space(header));
        let page = v.directory.as_ref().and_then(|d| d.page.as_ref());
        let visible = page.or_else(|| v.directory.as_ref()?.previous.as_ref());
        let n = total(rows.total);
        let mut seen: HashSet<_> = rows.rows.iter().map(|r| r.first.thread).collect();
        let searching = !v.search.borrow().raw_text().trim().is_empty();
        let mut working = Vec::new();
        let mut rest = Vec::new();
        for item in v
            .active_threads()
            .chain(visible.into_iter().flat_map(|p| &p.items))
        {
            if !seen.insert(item.thread) {
                continue;
            }
            if item.state == State::Working {
                working.push(item);
            } else if item.state != State::NeedsYou || (searching && n == 0) {
                // A thread title can match even when none of its cards do.
                rest.push(item);
            }
        }
        let empty = page.is_some_and(|p| p.next.is_none()) && working.is_empty() && rest.is_empty();
        let mut waiting = col("Waiting section");
        if n > 0 {
            let heading = self.section_heading(QueueNeedsMe, n);
            waiting = waiting.child(self.with_menu_space(heading));
        } else if !searching && !empty && page.is_some() {
            let clear = col("Inbox clear")
                .gap(Space::S1)
                .pad_top(Space::S2)
                .child(
                    text(t(self.lang, QueueNothingNeedsAttention))
                        .named("Inbox clear status")
                        .role(roles::ROW)
                        .ink(Ink::Secondary)
                        .wrap(),
                )
                .child(note(t(self.lang, QueueEmptyHint)).named("Inbox clear hint"));
            body = body.child(self.with_menu_space(clear));
        }
        if n > 0 || empty || !v.session.borrow().drafts.is_empty() {
            let content = waiting.child(self.list(rows, empty)).pad_top(Space::S2);
            body = body.child(if n > 0 {
                content
            } else {
                self.with_menu_space(content)
            });
        }
        let now = chrono::Utc::now().timestamp_millis();
        for (heading, group) in [(ThreadProgress, working), (QueueThreads, rest)] {
            if group.is_empty() {
                continue;
            }
            let mut section = col("Thread section")
                .pad_top(Space::S3)
                .child(self.section_heading(heading, 0));
            for item in group {
                section = section.child(self.thread_item(item, now));
            }
            body = body.child(self.with_menu_space(section));
        }
        if visible.is_none() || (v.reading && page.is_some_and(|p| p.next.is_some())) {
            body = body.child(note(t(self.lang, BotsLoading)));
        } else if page.is_some_and(|p| p.next.is_some()) && !v.dirty {
            body =
                body.child(self.button(Action::MoreThreads, t(self.lang, BotsMoreConversations)));
        }
        body
    }

    pub(super) fn small_avatar(
        &self,
        thread: Uuid,
        room: bool,
        name: &str,
        face: Option<u8>,
    ) -> El {
        if room && let Some(faces) = self.room_faces(thread, SMALL_FACE.value as u16) {
            leaf("Room faces", faces).decorative()
        } else if let Some(face) = face {
            leaf("Inbox avatar", FaceLeaf::still(face, name, SMALL_FACE)).decorative()
        } else {
            icon(icons::CHATS_CIRCLE, IconSize::M)
                .decorative()
                .w(SMALL_FACE)
                .h(SMALL_FACE)
        }
    }

    fn thread_item(&mut self, item: &threads::Row, now: i64) -> El {
        let l = self.lang;
        let bot = self
            .view
            .snapshot
            .as_ref()
            .and_then(|s| s.bots.iter().find(|b| Some(b.id.as_uuid()) == item.bot));
        let source = bot.map_or_else(
            || t(l, if item.room { QueueRoom } else { BotsTitle }),
            |b| b.config.name.as_str(),
        );
        let mark = self.small_avatar(item.thread, item.room, source, bot.map(|b| b.avatar()));
        let title = if item.title.trim().is_empty() || item.title == koru_ai_core::NEW_CHAT_TITLE {
            t(
                l,
                if item.kind == "main" {
                    ThreadMain
                } else {
                    ChatsNew
                },
            )
        } else {
            &item.title
        };
        let working = item.state == State::Working;
        let status = if working {
            t(
                l,
                if item.kind == "routine" {
                    CanvasStatusRunningPlain
                } else {
                    RunStatusRunning
                },
            )
            .into()
        } else {
            short_date(l, &self.view.zone, item.activity_ms, now)
        };
        self.quiet_row(
            Action::Conversation(item.thread),
            mark,
            title,
            source,
            &status,
            working,
        )
    }

    pub(super) fn quiet_row(
        &mut self,
        action: Action,
        avatar: El,
        title: &str,
        source: &str,
        status: &str,
        working: bool,
    ) -> El {
        let waiting = matches!(action, Action::View(_));
        let mut labels = vec![
            text(title)
                .named("Item title")
                .role(roles::UI)
                .weight(if waiting {
                    FontWeight::Medium
                } else {
                    FontWeight::Regular
                })
                .truncate()
                .max_w(Length::Runtime(
                    (self.width * 0.54).min(430.),
                    "Inbox title width",
                )),
        ];
        if self.width >= 350. && !source.is_empty() {
            labels.push(
                text(source)
                    .named("Item source")
                    .role(roles::ROW)
                    .weight(FontWeight::Regular)
                    .ink(Ink::Secondary)
                    .truncate()
                    .max_w(Length::Runtime(self.width * 0.18, "Inbox source width")),
            );
        }
        labels.push(spacer());
        let mut parts = vec![avatar, across(self.lang, "Inbox identity", labels).fill()];
        if working {
            parts.push(
                icon(icons::CIRCLE_NOTCH, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary),
            );
        }
        parts.push(
            text(status)
                .named("Item state")
                .role(roles::ROW)
                .weight(FontWeight::Regular)
                .ink(if waiting { Ink::Accent } else { Ink::Secondary })
                .truncate()
                .max_w(Length::Runtime(self.width * 0.32, "Inbox status width")),
        );
        let label = format!("{title} · {source} · {status}");
        let button = self
            .nav_target(action, label, parts)
            .named("Inbox row")
            .pad_x(Space::S2)
            .min_h(Metric::new("INBOX_ROW", pitch(true)))
            .gap(Space::S2_5);
        if let Action::View(id @ CardId::Result(_)) = action {
            let key = self.view.control_key(action);
            let more = self.more_button(id);
            across(
                self.lang,
                "Waiting result",
                vec![button.states(&RESULT_TARGET).fill(), more],
            )
            .gap(Space::S0)
            .radius(Radius::M)
            .activity([key, self.view.control_key(Action::More(id))])
            .hit_as(key)
            .selected(self.view.menu == Some(Menu::Row(id)))
            .states(&RESULT_ROW)
        } else if waiting {
            self.with_menu_space(button.states(&BOT_ROW_STATES))
        } else {
            button.states(&BOT_ROW_STATES)
        }
    }
}

fn short_date(l: Lang, z: &SystemZone, ms: i64, now: i64) -> String {
    if ms <= 0 {
        return String::new();
    }
    let d = z.wall_of(ms);
    let today = z.wall_of(now).date();
    if d.date() == today {
        return d.format("%H:%M").to_string();
    }
    if Some(d.date()) == today.pred_opt() {
        return t(l, TimeYesterday).into();
    }
    koru_i18n::time::absolute_date(
        l,
        DateTimeParts {
            year: d.year(),
            month: d.month() as u8,
            day: d.day() as u8,
            hour: 0,
            minute: 0,
            second: 0,
        },
        d.year() != today.year(),
    )
}
