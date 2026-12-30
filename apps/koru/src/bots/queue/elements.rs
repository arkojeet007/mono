// SPDX-License-Identifier: MPL-2.0
//! A single element tree supplies the list, card, menu and recovery views.
use super::*;
mod history_view;
mod quiet;
use crate::bots::{faces::FaceLeaf, view::controls::ButtonLeaf};
use Key::*;
use chrono::{Datelike, Timelike};
use koru_draw::{
    el::{
        El, ElState, FrameCx, Leaf, Length, Role, col, divider, icon, leaf, row, scroll_y, spacer,
        text,
    },
    geometry::Rect,
    icons,
    theme::{IconSize, Ink, Line, Metric, Radius, Space, Surface, roles},
};
use koru_i18n::{
    fill,
    time::{DateTimeParts, absolute},
};
use koru_time_zone::{SystemZone, ZoneRules};
use koru_ui::{button::ActionStyle, el_leaves::TextInputLeaf, text_input::InputStyle};
use vello::{Scene, kurbo::Affine};

pub(super) const LIST: Id = Id::surface("waiting", "list");
const FACE: Metric = Metric::new("WAITING_FACE", 36.);

struct Complete;

impl Leaf for Complete {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (36., 36.)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        use koru_draw::scene;
        let (x, y) = at.centre();
        let color = cx.palette().success;
        scene::stroke(scene, root, color, 2.4, &scene::circle(x, y, 15.));
        let mark = engine.icon_layout(icons::CHECK, 21.);
        scene::draw_layout(
            scene,
            root,
            &mark,
            x - mark.width() * 0.5,
            scene::centre_y_in(&mark, at),
            Some(color),
        );
    }
}

struct CenteredNote {
    text: String,
    width: f32,
    height: f32,
}

impl CenteredNote {
    fn new(text: impl Into<String>, max_width: f32) -> Self {
        let text = text.into();
        let width = max_width.max(1.);
        let height = crate::input_engine::with(|engine| {
            engine
                .simple_layout_wrapped_centered(&text, koru_draw::theme::role::row(), width)
                .height()
        });
        Self {
            text,
            width,
            height,
        }
    }
}

impl Leaf for CenteredNote {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.width, self.height)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _: ElState,
    ) {
        let layout = engine.simple_layout_wrapped_centered(
            &self.text,
            koru_draw::theme::role::row(),
            at.w.max(1.),
        );
        koru_draw::scene::draw_layout(
            scene,
            root,
            &layout,
            at.x,
            at.y,
            Some(Ink::Secondary.of(cx.palette())),
        );
    }
}

pub(super) fn pitch(quiet: bool) -> f32 {
    let ui = koru_draw::theme::role::ui().metrics.line_height;
    if quiet {
        ui.max(43.)
    } else {
        (ui * 2.).max(56.)
    }
}

mod filters;

fn date(l: Lang, z: &SystemZone, ms: i64) -> String {
    let d = z.wall_of(ms);
    absolute(
        l,
        DateTimeParts {
            year: d.year(),
            month: d.month() as u8,
            day: d.day() as u8,
            hour: d.hour() as u8,
            minute: d.minute() as u8,
            second: d.second() as u8,
        },
        false,
    )
}
fn across(l: Lang, name: &'static str, mut children: Vec<El>) -> El {
    if l.is_rtl() {
        children.reverse();
    }
    row(name).items_center().gap(Space::S2).children(children)
}
fn priority_parts(l: Lang, level: Level) -> (char, &'static str) {
    let (glyph, word) = match level {
        Level::High => (icons::CARET_DOUBLE_UP, ImportanceHigh),
        Level::Normal => (icons::EQUALS, ImportanceNormal),
        Level::Low => (icons::CARET_DOUBLE_DOWN, ImportanceLow),
    };
    (glyph, t(l, word))
}

fn note(words: impl Into<String>) -> El {
    text(words).role(roles::META).ink(Ink::Secondary).wrap()
}
fn title(words: impl Into<String>) -> El {
    text(words).role(roles::POPOVER_HEADING).wrap()
}
fn page_title(words: impl Into<String>) -> El {
    text(words).role(roles::PAGE_TITLE).wrap()
}
fn px(space: Space) -> f32 {
    space.px(FrameCx::root().profile)
}

struct Page<'a> {
    view: &'a QueueView,
    width: f32,
    lang: Lang,
    controls: Vec<(Id, Action)>,
    header: Option<El>,
    footer: Option<El>,
}

impl Page<'_> {
    fn id(&mut self, action: Action) -> Id {
        let key = self.view.control_key(action);
        self.controls.push((key, action));
        key
    }
    fn button(&mut self, a: Action, label: impl Into<String>) -> El {
        let label = label.into();
        let key = self.id(a);
        let bg = if self.view.focus == Some(a) {
            Surface::Selected
        } else if self.view.hot == Some(a) {
            Surface::Hover
        } else {
            Surface::Raised
        };
        row("Queue action")
            .id(key)
            .min_h(Metric::new("QUEUE_ACTION", 34.))
            .pad(Space::S2)
            .items_center()
            .radius(Radius::M)
            .bg(bg)
            .hit()
            .focusable()
            .action(koru_draw::el::Action::Click)
            .action(koru_draw::el::Action::Focus)
            .semantics(Role::Button)
            .name_text(label.clone())
            .child(text(label).wrap().fill())
    }

    // Compact actions take their translated width. Menus, question options and
    // other arbitrary user text retain wrapping rows.
    fn action(&mut self, a: Action, label: String) -> (El, f32) {
        if self.view.attached.is_none() && matches!(self.view.id(), Some(CardId::Result(_))) {
            let glyph = match a {
                Action::CopyResult => Some(icons::COPY),
                Action::Save => Some(icons::FLOPPY_DISK),
                Action::OpenThread => Some(icons::CHAT_CIRCLE),
                _ => None,
            };
            if let Some(glyph) = glyph {
                let button = self
                    .nav_action(
                        a,
                        label,
                        vec![icon(glyph, IconSize::S).decorative().ink(Ink::Secondary)],
                    )
                    .pad_x(Space::S2)
                    .w(Metric::new("CARD_TOOL", 32.));
                return (button, 32.);
            }
        }
        let style = match a {
            Action::Start
            | Action::Continue
            | Action::RetryStart
            | Action::Reply
            | Action::Copy
            | Action::Retry(_)
            | Action::Reload => ActionStyle::Primary,
            Action::Done if !self.view.draft().has_text() => ActionStyle::Primary,
            Action::Discard => ActionStyle::Destructive,
            Action::Next
            | Action::OpenThread
            | Action::Back
            | Action::ViewHistory
            | Action::Metrics(_)
            | Action::Edit(_) => ActionStyle::Ghost,
            _ => ActionStyle::Secondary,
        };
        let mut button = crate::input_engine::with(|e| {
            ButtonLeaf::new(e, label.clone(), style, false, self.view.focus == Some(a))
        });
        button.width += px(Space::S3);
        let width = button.width.ceil();
        if width > self.width {
            return (
                self.button(a, label)
                    .w(Length::Runtime(self.width, "available action width")),
                self.width,
            );
        }
        let target = leaf("Queue action", button)
            .semantic()
            .id(self.id(a))
            .w(Length::Runtime(width, "measured action"))
            .h(Metric::new("QUEUE_ACTION", 32.))
            .hit()
            .focusable()
            .action(koru_draw::el::Action::Click)
            .action(koru_draw::el::Action::Focus)
            .semantics(Role::Button)
            .name_text(label);
        (target, width)
    }

    fn actions(&mut self, name: &'static str, choices: Vec<(Action, String)>) -> El {
        let mut group = col(name).gap(Space::S2);
        let centered = matches!(choices.first(), Some((Action::Return, _)));
        if centered {
            group = group.items_center();
        }
        let mut line = vec![];
        let mut used = 0.;
        let gap = px(Space::S2);
        let mut split = false;
        let flush = |mut line: Vec<El>, width: f32, available: f32, l: Lang, split: bool| {
            if !centered && l.is_rtl() && available - width >= gap && !split {
                line.push(spacer());
            }
            across(l, name, line)
        };
        for (a, label) in choices {
            let (button, w) = self.action(a, label);
            if !line.is_empty() && used + gap + w > self.width {
                group = group.child(flush(
                    std::mem::take(&mut line),
                    used,
                    self.width,
                    self.lang,
                    split,
                ));
                used = 0.;
                split = false;
            }
            if a == Action::CopyResult && !line.is_empty() && used + 2. * gap + w <= self.width {
                line.push(spacer());
                used += gap;
                split = true;
            }
            if !line.is_empty() {
                used += gap;
            }
            line.push(button);
            used += w;
        }
        if !line.is_empty() {
            group = group.child(flush(line, used, self.width, self.lang, split));
        }
        group
    }
    fn field(&mut self, i: usize, label: &str) -> El {
        let a = Action::Input(i);
        let focused = self.view.focus == Some(a);
        let mut style = InputStyle::form(focused);
        let result =
            self.view.attached.is_none() && matches!(self.view.id(), Some(CardId::Result(_)));
        if self.view.current.is_none() || result {
            style.border = None;
            style.fill = None;
        }
        leaf(
            if self.view.current.is_none() {
                "Inbox search"
            } else {
                "Card answer"
            },
            TextInputLeaf {
                input: self.view.inputs[i].clone(),
                style,
                placeholder: label.to_owned(),
                focused,
                height: 36.,
            },
        )
        .semantic()
        .id(self.id(a))
        .semantics(Role::TextInput)
        .name_text(label.to_owned())
        .hit()
        .focusable()
        .action(koru_draw::el::Action::Focus)
    }
    fn review_reply(&mut self, field: El, ready: bool, address: Address) -> El {
        let recording = self.view.recording.is_some();
        let mut parts = vec![];
        if self.view.floating {
            let plus = self
                .nav_action(
                    Action::AddContext,
                    t(self.lang, AiComposerAddContext).into(),
                    vec![
                        icon(icons::PLUS, IconSize::S)
                            .decorative()
                            .ink(Ink::Secondary),
                    ],
                )
                .pad_x(Space::S1_5);
            let voice = self
                .nav_action(
                    Action::Dictate,
                    t(
                        self.lang,
                        if recording {
                            AiDictationStop
                        } else {
                            AiDictate
                        },
                    )
                    .into(),
                    vec![
                        icon(
                            if recording {
                                icons::STOP
                            } else {
                                icons::MICROPHONE
                            },
                            IconSize::S,
                        )
                        .decorative()
                        .ink(if recording {
                            Ink::Accent
                        } else {
                            Ink::Secondary
                        }),
                    ],
                )
                .pad_x(Space::S1_5);
            parts.extend([plus, field.fill(), voice]);
        } else {
            if let Some(n) = address
                .bot
                .filter(|_| !address.room)
                .map(|bot| self.view.bot_waiting(bot))
                .filter(|n| *n > 0)
            {
                let label = number(self.lang, n);
                let pill =
                    crate::input_engine::with(|e| koru_ai_ui::QueuePill::control(e, label.clone()));
                parts.push(
                    pill.id(self.id(Action::OpenThread))
                        .hit()
                        .focusable()
                        .action(koru_draw::el::Action::Click)
                        .action(koru_draw::el::Action::Focus)
                        .semantics(Role::Button)
                        .name_text(format!("{} · {label}", t(self.lang, BotsReviewBackToChat))),
                );
            }
            parts.push(field.fill());
        }
        let ready = ready && !recording;
        let glyph = icon(icons::ARROW_UP, IconSize::S)
            .decorative()
            .ink(if ready { Ink::Accent } else { Ink::Hint });
        let send = if ready {
            self.nav_action(
                Action::Reply,
                t(self.lang, AiComposerSend).into(),
                vec![glyph],
            )
        } else {
            row("Send reply").disabled(true).items_center().child(glyph)
        }
        .radius(Radius::Full)
        .bg(Surface::Chip)
        .w(Metric::new("REPLY_SEND", 28.))
        .h(Metric::new("REPLY_SEND", 28.))
        .pad_x(Space::S1_5);
        parts.push(send);
        let content = across(self.lang, "Reply composer", parts)
            .gap(Space::S1)
            .h(Metric::new("REPLY_FIELD", 42.))
            .pad_x(Space::S2)
            .radius(Radius::Full)
            .bg(Surface::Raised);
        col("Reply field")
            .radius(Radius::Full)
            .pad(Space::Px(1.))
            .bg(if self.view.focus == Some(Action::Input(0)) {
                Surface::Selected
            } else {
                Surface::Chip
            })
            .child(content)
    }

    fn chip_label(lang: Lang, c: &Chip) -> String {
        match c.filter {
            Filter::Chats(_) => t(lang, ChatsTitle).to_owned(),
            Filter::Room(_) => Self::room_label(lang, &c.label),
            _ => c.label.clone(),
        }
    }
    fn nav_action(&mut self, a: Action, label: String, parts: Vec<El>) -> El {
        let button = self.nav_target(a, label, parts);
        if self.view.hot == Some(a) || (self.view.focus == Some(a) && koru_draw::focus::shown()) {
            button.bg(Surface::Hover)
        } else {
            button
        }
    }

    fn nav_target(&mut self, a: Action, label: String, mut parts: Vec<El>) -> El {
        if self.lang.is_rtl() {
            parts.reverse();
        }
        row("Queue navigation")
            .id(self.id(a))
            .items_center()
            .gap(Space::S1_5)
            .min_h(Metric::new("QUEUE_NAV", 28.))
            .radius(Radius::M)
            .hit()
            .focusable()
            .action(koru_draw::el::Action::Click)
            .action(koru_draw::el::Action::Focus)
            .semantics(Role::Button)
            .name_text(label)
            .children(parts)
    }

    fn menu_item(&mut self, a: Action, symbol: char, label: impl Into<String>) -> El {
        self.menu_choice(a, Some(symbol), label.into(), None, false)
    }

    fn menu_choice(
        &mut self,
        a: Action,
        symbol: Option<char>,
        label: String,
        count: Option<u64>,
        selected: bool,
    ) -> El {
        let mut parts = Vec::new();
        if let Some(glyph) = symbol {
            parts.push(icon(glyph, IconSize::S).decorative().ink(Ink::Secondary));
        }
        parts.push(text(&label).role(roles::ROW).wrap().fill());
        let mut name = label;
        if let Some(n) = count {
            let value = number(self.lang, n);
            name = format!("{name} · {value}");
            parts.push(note(value));
        }
        if selected {
            parts.push(
                icon(icons::CHECK, IconSize::S)
                    .decorative()
                    .ink(Ink::Accent),
            );
        }
        let item = self
            .nav_action(a, name, parts)
            .pad_x(Space::S2)
            .pad_y(Space::S1_5)
            .min_h(Metric::new("QUEUE_CHOICE", 32.));
        if selected {
            item.selected(true).bg(Surface::Selected)
        } else {
            item
        }
    }

    fn menu_caption(label: impl Into<String>) -> El {
        text(label)
            .role(roles::META)
            .ink(Ink::Secondary)
            .truncate()
            .pad_x(Space::S2)
            .pad_y(Space::S1)
    }
    fn menu(&mut self, menu: Menu) -> El {
        let v = self.view;
        let l = self.lang;
        let w = |k| t(l, k);
        let mut page = col("Waiting actions")
            .id(Id::surface("waiting", "menu"))
            .gap(Space::S0_5)
            .semantics(Role::Menu)
            .name(QueueActions);
        match menu {
            Menu::Calendar => return page.child(self.calendar_grid()),
            Menu::Context => {
                use koru_ai_ui::ComputerPickerKind;
                page = page
                    .child(Self::menu_caption(w(QueueInsertPath)))
                    .child(self.menu_item(
                        Action::InsertPath(ComputerPickerKind::File),
                        icons::FILE,
                        w(AiComposerComputerFile),
                    ))
                    .child(self.menu_item(
                        Action::InsertPath(ComputerPickerKind::Folder),
                        icons::FOLDER,
                        w(AiComposerComputerFolder),
                    ));
            }
            Menu::RunDetails => {
                if let Some(card) = &v.current
                    && let Some(run) = &card.run
                {
                    page = page.child(Self::menu_caption(w(BotsRunDetails)));
                    let stat = |key, value: String| {
                        across(
                            l,
                            "Run measurement",
                            vec![
                                text(w(key))
                                    .role(roles::META)
                                    .ink(Ink::Secondary)
                                    .truncate()
                                    .fill(),
                                text(value).role(roles::META).truncate(),
                            ],
                        )
                        .pad_x(Space::S2)
                        .pad_y(Space::S1)
                    };
                    if let Some(ms) = run.took_ms {
                        page = page.child(stat(BotsRunTookLabel, koru_i18n::time::elapsed(l, ms)));
                    }
                    if let Some(tokens) = &run.tokens {
                        if let Some(model) = &tokens.model {
                            page = page.child(Self::menu_caption(model));
                        }
                        for (key, value) in [
                            (BotsRunInput, tokens.input),
                            (BotsRunOutput, tokens.output),
                            (BotsRunReasoning, tokens.reasoning),
                            (BotsRunCacheRead, tokens.cache_read),
                            (BotsRunCacheWrite, tokens.cache_write),
                            (BotsRunModelCallsLabel, tokens.model_calls),
                        ] {
                            if let Some(n) = value {
                                page = page.child(stat(key, koru_i18n::number::decimal(l, n)));
                            }
                        }
                    }
                    if let Some(id) = card.card.address.routine
                        && v.catalog
                            .iter()
                            .any(|r| r.share.routine == id && !r.deleted)
                    {
                        page = page.child(divider(Line::Divider)).child(self.menu_item(
                            Action::Metrics(id),
                            icons::CHART_BAR,
                            w(MetricsView),
                        ));
                    }
                }
            }
            Menu::Confirm(_) => unreachable!("clear is a modal prompt"),
            Menu::Chips => {
                // The underlying layout has already fitted the chips and promoted
                // the active filter. Use those exact choices after every resize.
                let visible: Vec<_> = v
                    .controls
                    .iter()
                    .filter_map(|(_, action)| match action {
                        Action::Filter(Some(filter)) => Some(*filter),
                        _ => None,
                    })
                    .collect();
                for c in v
                    .chips
                    .iter()
                    .filter(|c| c.count > 0 && !visible.contains(&c.filter))
                {
                    page = page.child(self.overflow_choice(c));
                }
            }
            Menu::Bot(bot) => {
                if let Some((all, shares, clear)) = &v.frozen {
                    page = page.child(self.menu_choice(
                        Action::Filter(None),
                        Some(icons::STACK),
                        w(BotsRoutineAll).into(),
                        Some(*all),
                        !matches!(v.filter, Some(Filter::Routine(_))),
                    ));
                    let mut first = true;
                    for info in shares
                        .iter()
                        .filter(|r| r.bot == bot && r.share.questions + r.share.results > 0)
                    {
                        if first {
                            page = page.child(divider(Line::Divider));
                            first = false;
                        }
                        let s = &info.share;
                        let filter = Some(Filter::Routine(s.routine));
                        page = page.child(self.menu_choice(
                            Action::Filter(filter),
                            None,
                            s.name.clone(),
                            Some(s.questions + s.results),
                            v.filter == filter,
                        ));
                    }
                    if let Some(clear) = clear {
                        page = page.child(divider(Line::Divider)).child(self.menu_item(
                            Action::Clear(*clear),
                            icons::CHECKS,
                            fill(w(BotsReviewClearAll), &[&number(l, clear.count)]),
                        ));
                    }
                } else {
                    page = page.child(note(w(BotsLoading)));
                }
            }
            Menu::Row(id) => {
                if let Some((_, shares, all)) = &v.frozen
                    && let Some(row) = v.menu_address(id)
                    && let Some(info) = shares
                        .iter()
                        .find(|r| Some(r.share.routine) == row.routine && Some(r.bot) == row.bot)
                {
                    let s = &info.share;
                    page = page.child(Self::menu_caption(&s.name));
                    if let Some(boundary) = info
                        .through_sequence
                        .map(Boundary::Sequence)
                        .or_else(|| {
                            all.map(|c| c.boundary)
                                .filter(|b| matches!(b, Boundary::Cards(_)))
                        })
                        .filter(|_| s.results > 0)
                    {
                        let clear = Clear {
                            bot: info.bot,
                            routine: Some(s.routine),
                            boundary,
                            count: s.results,
                            pause: None,
                        };
                        page = page.child(self.menu_item(
                            Action::Clear(clear),
                            icons::CHECKS,
                            if s.results == 1 {
                                w(QueueClearOne).to_owned()
                            } else {
                                fill(w(QueueClearResults), &[&number(l, s.results)])
                            },
                        ));
                        if !info.deleted && s.enabled {
                            page = page.child(self.menu_item(
                                Action::Clear(Clear {
                                    pause: Some(s.revision),
                                    ..clear
                                }),
                                icons::PAUSE,
                                format!("{}…", w(QueueClearPause)),
                            ));
                        }
                    }
                    if !info.deleted {
                        if !self.controls.is_empty() {
                            page = page.child(divider(Line::Divider));
                        }
                        page = page
                            .child(self.menu_item(
                                Action::Edit(s.routine),
                                icons::PENCIL,
                                w(DelegateScheduleEditTitle),
                            ))
                            .child(self.menu_item(
                                Action::Metrics(s.routine),
                                icons::CHART_BAR,
                                w(MetricsView),
                            ));
                    }
                }
            }
        }
        if self.controls.is_empty() {
            page.child(self.button(Action::Cancel, w(BotsDialogCancel)))
        } else {
            page
        }
    }

    fn room_label(lang: Lang, name: &str) -> String {
        let kind = t(lang, QueueRoom);
        if name.trim().is_empty() {
            kind.to_owned()
        } else {
            format!("{kind} · {name}")
        }
    }

    fn source(&self, a: Address) -> (String, Option<u8>) {
        let s = self.view.snapshot.as_ref();
        if a.room {
            if let Some(r) = s.and_then(|s| s.rooms.iter().find(|r| r.thread == a.thread)) {
                return (Self::room_label(self.lang, &r.title), None);
            }
            let label = s
                .and_then(|s| {
                    s.activity
                        .rooms
                        .iter()
                        .find(|r| r.thread.as_uuid() == a.thread)
                })
                .map(|r| r.title.clone())
                .unwrap_or_default();
            return (Self::room_label(self.lang, &label), None);
        }
        s.and_then(|s| s.bots.iter().find(|b| Some(b.id.as_uuid()) == a.bot))
            .map(|b| (b.config.name.clone(), Some(b.avatar())))
            .unwrap_or_else(|| (t(self.lang, BotsTitle).to_owned(), None))
    }

    fn room_faces(
        &self,
        thread: uuid::Uuid,
        size: u16,
    ) -> Option<koru_chats_ui::inbox::RoomAvatar> {
        let room = self
            .view
            .snapshot
            .as_ref()?
            .rooms
            .iter()
            .find(|r| r.thread == thread)?;
        koru_chats_ui::inbox::RoomAvatar::new(room, size)
    }

    fn avatar(&self, a: Address, name: &str, face: Option<u8>) -> El {
        if a.room
            && let Some(faces) = self.room_faces(a.thread, 36)
        {
            return leaf("Room faces", faces).decorative();
        }
        if let Some(face) = face {
            leaf("Waiting avatar", FaceLeaf::still(face, name, FACE)).decorative()
        } else {
            icon(icons::CHATS_CIRCLE, IconSize::L)
                .decorative()
                .w(FACE)
                .h(FACE)
        }
    }

    fn waiting(
        &mut self,
        a: Address,
        title: &str,
        status: String,
        draft: bool,
        z: &SystemZone,
    ) -> El {
        let (name, face) = self.source(a);
        let id = a.order.id;
        if self.view.quiet_inbox() && !draft {
            let mark = self.small_avatar(a.thread, a.room, &name, face);
            return self.quiet_row(Action::View(id), mark, title, &name, &status, false);
        }
        let mark = self.avatar(a, &name, face);
        let key = self.id(if draft {
            Action::Draft(id)
        } else {
            Action::View(id)
        });
        let when = if self.view.floating {
            koru_i18n::time::relative_long(
                self.lang,
                a.order.at_ms,
                chrono::Utc::now().timestamp_millis(),
            )
        } else {
            date(self.lang, z, a.order.at_ms)
        };
        let mut source = format!("{name} · {when}");
        if draft {
            source = format!("{} · {name}", t(self.lang, QueueAlready));
        }
        let menu = (!draft && matches!(id, CardId::Result(_))).then(|| {
            (
                self.view.control_key(Action::More(id)),
                self.more_button(id),
            )
        });
        koru_ai_ui::waiting_row(
            key,
            mark,
            title,
            &source,
            &status,
            self.lang.is_rtl(),
            draft,
            menu,
        )
    }

    fn more_button(&mut self, id: CardId) -> El {
        let action = Action::More(id);
        let visible = !self.view.quiet_inbox()
            || self.view.menu == Some(Menu::Row(id))
            || [self.view.hot, self.view.focus]
                .into_iter()
                .flatten()
                .any(|a| a == action || a == Action::View(id));
        let label = t(self.lang, QueueActions).to_owned();
        let glyph = if visible {
            vec![
                icon(icons::DOTS_THREE, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary),
            ]
        } else {
            vec![]
        };
        let button = if self.view.quiet_inbox() {
            self.nav_target(action, label, glyph)
                .states(&quiet::RESULT_TARGET)
        } else {
            let button = self.nav_action(action, label, glyph);
            if self.view.menu == Some(Menu::Row(id)) {
                button.bg(Surface::Selected)
            } else {
                button
            }
        };
        button
            .pad_x(Space::S2)
            .w(Metric::new("QUEUE_MORE", px(Space::S8)))
            .pad_y(Space::S2)
    }

    fn list(&mut self, rows: &Rows, show_empty: bool) -> El {
        let l = self.lang;
        let w = |k| t(l, k);
        let v = self.view;
        let z = &v.zone;
        let mut page = col("Needs you").gap(Space::S2);
        let n = total(rows.total);
        let s = v.session.borrow();
        if n == 0 && !show_empty {
            // Other sections are populated or still loading. Keep local drafts below.
        } else if n == 0 && !v.search.borrow().raw_text().trim().is_empty() {
            page = page.child(note(w(ThreadNone)));
        } else if n == 0 {
            let hint_text = w(QueueEmptyHint);
            let mut empty = col("Empty queue")
                .items_center()
                .gap(Space::S5)
                .child(leaf("Caught up", Complete).decorative())
                .child(
                    col("Empty queue heading")
                        .items_center()
                        .gap(Space::S2)
                        .child(
                            page_title(w(QueueNothing))
                                .named("Empty queue title")
                                .max_w(Length::Runtime(self.width, "available title width")),
                        )
                        .child(
                            leaf(
                                "Empty queue description",
                                CenteredNote::new(hint_text, self.width.min(380.)),
                            )
                            .semantic()
                            .id(Id::surface("waiting", "empty-hint"))
                            .semantics(Role::Group)
                            .name(QueueEmptyHint),
                        ),
                );
            if s.answered != 0 || s.read != 0 {
                empty = empty.child(
                    text(fill(
                        w(QueueSession),
                        &[&number(l, s.answered), &number(l, s.read)],
                    ))
                    .role(roles::ROW)
                    .ink(Ink::Secondary)
                    .max_w(Length::Runtime(self.width, "available summary width"))
                    .wrap(),
                );
            }
            if v.supports_history() {
                empty = empty.child(self.actions(
                    "Empty queue actions",
                    vec![(Action::Return, w(QueueBackChat).into())],
                ));
            }
            // Let the stack grow and scroll when translations wrap. A
            // pending draft stays within reach instead of below a large gap.
            let height = if s.drafts.is_empty() && v.problem.is_none() {
                (v.viewport.1 * 0.72).max(0.)
            } else {
                0.
            };
            page = page.child(
                row("Empty queue area")
                    .min_h(Length::Runtime(height, "empty queue space"))
                    .items_center()
                    .child(empty.fill()),
            );
        } else {
            if v.ended {
                page = page.child(title(fill(w(QueueRemaining), &[&number(l, n)])));
            }
            if v.first > 0 {
                page = page.child(self.button(Action::Earlier, w(QueueEarlier)));
            }
            let mut body = col("Waiting items")
                .id(Id::surface("waiting", "rows"))
                .semantics(Role::List)
                .name(if v.quiet_inbox() {
                    QueueNeedsMe
                } else {
                    AssignmentNeedsYou
                });
            // A fixed minimum row height and two single lines give exact
            // spacer heights without shaping text beyond the viewport.
            let pitch = pitch(v.quiet_inbox());
            let len = rows.rows.len();
            let visible = (v.viewport.1 / pitch).ceil() as usize + 12;
            let start = ((v.content_scroll() / pitch) as usize)
                .saturating_sub(9)
                .min(len.saturating_sub(visible));
            let end = (start + visible).min(len);
            if start > 0 {
                body = body.child(
                    row("Earlier rows").h(Metric::new("WAITING_ABOVE", pitch * start as f32)),
                );
            }
            let mut level = None;
            let priorities = v.supports_importance()
                && rows.rows.iter().any(|r| !r.first.order.level.is_normal());
            for r in &rows.rows[start..end] {
                if priorities && level != Some(r.first.order.level) {
                    let next = r.first.order.level;
                    level = Some(next);
                    let (symbol, label) = priority_parts(l, next);
                    body = body.child(
                        across(
                            l,
                            "Priority heading",
                            vec![
                                icon(symbol, IconSize::S).decorative().ink(Ink::Secondary),
                                note(label),
                                spacer(),
                            ],
                        )
                        .gap(Space::S1)
                        .pad_y(Space::S2)
                        .id(Id::model(next as u128, "importance-heading"))
                        .semantics(Role::Heading)
                        .name_text(label),
                    );
                }
                let label = if r.title.is_empty()
                    || (matches!(r.first.order.id, CardId::Question(_)) && !r.preview.is_empty())
                {
                    &r.preview
                } else {
                    &r.title
                };
                let status = fill(
                    w(if r.first.order.to_read {
                        QueueRead
                    } else {
                        QueueAnswer
                    }),
                    &[&number(l, r.count)],
                );
                body = body.child(self.waiting(r.first, label, status, false, z));
            }
            if end < len {
                body = body.child(
                    row("Later rows").h(Metric::new("WAITING_BELOW", pitch * (len - end) as f32)),
                );
            }
            page = page.child(body);
            if v.more {
                page = page.child(self.button(Action::MoreRows, w(QueueLater)));
            }
        }
        let mut drafts: Vec<_> = s
            .drafts
            .values()
            .filter(|(o, d)| {
                o.settled && d.has_text() && v.root.is_none_or(|b| Some(b) == o.card.address.bot)
            })
            .collect();
        drafts.sort_by_key(|(o, _)| o.card.address.order);
        if !drafts.is_empty() {
            let draft_label = format!("{} · {}", w(QueueNotSent), number(l, drafts.len() as u64));
            page = page.child(
                title(draft_label.clone())
                    .id(Id::surface("waiting", "drafts"))
                    .semantics(Role::Heading)
                    .name_text(draft_label),
            );
            for (o, _) in drafts {
                page = page.child(
                    self.waiting(
                        o.card.address,
                        o.card
                            .item
                            .question
                            .as_ref()
                            .map(|q| match &q.prompt {
                                thread::Prompt::Approval { summary, .. } => summary.as_str(),
                                thread::Prompt::Questions { questions, .. } => questions
                                    .first()
                                    .map_or(&o.card.item.name, |q| &q.question)
                                    .as_str(),
                            })
                            .unwrap_or(&o.card.item.name),
                        w(QueueViewDraft).to_owned(),
                        true,
                        z,
                    ),
                );
            }
        }
        page
    }

    fn card_header(&mut self, opened: &Opened) -> El {
        let address = opened.card.address;
        let name = opened.card.item.name.as_str();
        let (source, face) = self.source(address);
        let title = if name.trim().is_empty() {
            &source
        } else {
            name
        };
        let kind = if address.room {
            t(self.lang, QueueRoom)
        } else {
            &source
        };
        let when = if self.view.floating {
            koru_i18n::time::relative_long(
                self.lang,
                address.order.at_ms,
                chrono::Utc::now().timestamp_millis(),
            )
        } else {
            date(self.lang, &self.view.zone, address.order.at_ms)
        };
        let mut meta = if kind == title {
            when
        } else {
            format!("{kind} · {when}")
        };
        let facts = opened
            .run
            .as_ref()
            .map(|run| koru_ai_ui::ReviewBody::run_facts(self.lang, run))
            .unwrap_or_default();
        if self.view.floating
            && let Some(bot) = address.bot
        {
            let l = self.lang;
            let narrow = self.width < 450.;
            let mut pager = self.pager(opened);
            let title_room = (self.width - if narrow { 114. } else { 258. }).max(0.);
            let menu = self.nav_action(
                Action::Menu(bot),
                format!("{title} · {meta}"),
                vec![
                    text(title)
                        .role(roles::PANE_TITLE)
                        .truncate()
                        .max_w(Length::Runtime(title_room, "available routine name")),
                    icon(icons::CARET_DOWN, IconSize::S)
                        .decorative()
                        .ink(Ink::Secondary),
                ],
            );
            let mut top = vec![menu, spacer()];
            if !narrow {
                top.append(&mut pager);
            }
            if !opened.settled && address.routine.is_some() {
                top.push(self.more_button(opened.id()));
            }
            let schedule = self.schedule(opened, narrow);
            let source_width = crate::input_engine::with(|engine| {
                engine
                    .simple_layout(&meta, koru_draw::theme::role::meta())
                    .width()
                    .ceil()
            });
            let mut details = vec![
                text(meta)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate()
                    .fill()
                    .max_w(Length::Runtime(source_width, "source and timestamp")),
            ];
            if !facts.is_empty() {
                details.push(note("·"));
                details.push(
                    self.nav_action(
                        Action::RunDetails,
                        format!("{} · {facts}", t(l, BotsRunDetails)),
                        vec![
                            text(facts)
                                .role(roles::META)
                                .ink(Ink::Secondary)
                                .truncate()
                                .max_w(Length::Runtime((self.width * 0.5).min(200.), "run facts")),
                            icon(icons::CARET_DOWN, IconSize::S)
                                .decorative()
                                .ink(Ink::Secondary),
                        ],
                    )
                    .gap(Space::S1),
                );
            }
            let mut tools = Vec::new();
            let inline_pager = narrow && schedule.is_some();
            if let Some(schedule) = schedule {
                if !narrow {
                    tools.push(spacer());
                }
                tools.push(schedule);
            }
            let stacked = narrow || self.width < 560. && !tools.is_empty();
            if !stacked {
                details.append(&mut tools);
            }
            let identity = col("Card identity")
                .fill()
                .child(across(l, "Routine selector", top))
                .child(across(l, "Run details", details).gap(Space::S1_5));
            let heading = across(
                l,
                "Card heading",
                vec![self.avatar(address, &source, face), identity],
            );
            if !pager.is_empty() {
                if !inline_pager {
                    tools.push(spacer());
                }
                tools.append(&mut pager);
            }
            return if tools.is_empty() {
                heading
            } else {
                col("Routine heading")
                    .gap(Space::S1)
                    .child(heading)
                    .child(across(l, "Routine actions", tools).gap(Space::S1))
            };
        }
        if !facts.is_empty() {
            meta.push_str(" · ");
            meta.push_str(&facts);
        }
        let label = format!("{title} · {meta}");
        let mut parts = vec![
            self.avatar(address, &source, face),
            col("Card identity")
                .fill()
                .gap(Space::S0_5)
                .child(page_title(title))
                .child(note(meta)),
        ];
        if let Some(bot) = address.bot.filter(|_| self.view.attached.is_none()) {
            let a = Action::Menu(bot);
            parts.push(
                icon(icons::CARET_DOWN, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary),
            );
            let mut header = across(self.lang, "Card heading", parts)
                .id(self.id(a))
                .hit()
                .focusable()
                .action(koru_draw::el::Action::Click)
                .action(koru_draw::el::Action::Focus)
                .semantics(Role::Button)
                .name_text(label)
                .radius(Radius::M);
            if self.view.focus == Some(a) {
                header = header.bg(Surface::Selected);
            } else if self.view.hot == Some(a) {
                header = header.bg(Surface::Hover);
            }
            header
        } else {
            across(self.lang, "Card heading", parts)
                .id(Id::surface("waiting", "card-title"))
                .semantics(Role::Heading)
                .name_text(label)
        }
    }

    fn schedule(&mut self, opened: &Opened, narrow: bool) -> Option<El> {
        let address = opened.card.address;
        let info = self.view.catalog.iter().find(|r| {
            Some(r.share.routine) == address.routine && Some(r.bot) == address.bot && !r.deleted
        })?;
        if opened.settled {
            return None;
        }
        let l = self.lang;
        let share = &info.share;
        let (glyph, action, label) = if share.enabled {
            let now = chrono::Utc::now().timestamp_millis();
            let next = match share.next_due_ms {
                Some(at) if at.saturating_sub(now) < 60_000 => {
                    fill(t(l, BotsRoutineNextAt), &[t(l, TimeNow)])
                }
                Some(at) => fill(
                    t(l, QueueNextIn),
                    &[&koru_i18n::time::relative_narrow(l, now, at)],
                ),
                None => t(l, BotsRoutineOn).to_owned(),
            };
            (icons::PAUSE, SchedulePause, next)
        } else {
            (
                icons::PLAY,
                ScheduleResume,
                t(l, BotsRoutinePausedState).to_owned(),
            )
        };
        let command = Action::SetEnabled {
            routine: share.routine,
            revision: share.revision,
            enabled: !share.enabled,
        };
        let next = text(&label)
            .role(roles::META)
            .ink(Ink::Secondary)
            .truncate();
        let parts = vec![
            if narrow { next.fill() } else { next },
            icon(glyph, IconSize::S).decorative().ink(Ink::Secondary),
        ];
        let ready = self.view.pending.is_none()
            && self.view.problem.is_none()
            && self.view.seek.is_none()
            && !self
                .view
                .session
                .borrow()
                .retries
                .contains_key(&Some(opened.id()));
        let control = if ready {
            self.nav_action(command, format!("{} · {label}", t(l, action)), parts)
        } else {
            across(l, "Schedule status", parts)
        };
        Some(if narrow {
            control.fill().pad_x(Space::S1)
        } else {
            control
        })
    }

    fn navigation(&mut self) -> El {
        let v = self.view;
        let l = self.lang;
        let rtl = l.is_rtl();
        let label = t(
            l,
            if v.returns_to_chat() {
                QueueBackChat
            } else {
                QueueBackInbox
            },
        )
        .to_owned();
        let back = {
            self.nav_action(
                Action::Back,
                label.clone(),
                vec![
                    icon(
                        if rtl {
                            icons::ARROW_RIGHT
                        } else {
                            icons::ARROW_LEFT
                        },
                        IconSize::S,
                    )
                    .decorative()
                    .ink(Ink::Secondary),
                    text(label).role(roles::ROW).ink(Ink::Secondary).truncate(),
                ],
            )
        };
        let Some(card) = v.current.as_ref() else {
            return across(l, "Back to queue", vec![back, spacer()]);
        };
        let tools = self.pager(card);
        if self.width < 420. && !tools.is_empty() {
            return col("Card navigation")
                .gap(Space::S1)
                .child(across(l, "Queue return", vec![back, spacer()]))
                .child(across(l, "Card tools", tools));
        }
        let mut parts = vec![back, spacer()];
        parts.extend(tools);
        across(l, "Card navigation", parts)
    }

    fn pager(&mut self, card: &Opened) -> Vec<El> {
        let v = self.view;
        let l = self.lang;
        let rtl = l.is_rtl();
        let mut tools = Vec::new();
        if let Some(rows) = &v.rows
            && !card.settled
            && total(rows.total) > 0
        {
            let n = total(rows.total);
            let at = (v.previous_cards.len() as u64 + 1).min(n);
            let ready = v.seek.is_none() && v.pending.is_none() && v.problem.is_none();
            let mut arrow = |prev: bool, enabled: bool| {
                let symbol = if prev != rtl {
                    icons::CARET_LEFT
                } else {
                    icons::CARET_RIGHT
                };
                let glyph = icon(symbol, IconSize::S)
                    .decorative()
                    .ink(if ready && enabled {
                        Ink::Secondary
                    } else {
                        Ink::Hint
                    });
                if !ready || !enabled {
                    return row("Pager end").pad(Space::S1).child(glyph);
                }
                let (action, key) = if prev {
                    (Action::PreviousCard, MetricsPrevious)
                } else {
                    (Action::NextCard, QueueNext)
                };
                self.nav_action(action, t(l, key).into(), vec![glyph])
                    .pad_x(Space::S1)
            };
            tools.push(arrow(true, at > 1));
            tools.push(
                text(fill(t(l, AiFindCount), &[&number(l, at), &number(l, n)]))
                    .role(roles::ROW)
                    .ink(Ink::Secondary)
                    .max_w(Length::Runtime(78., "card count"))
                    .truncate(),
            );
            tools.push(arrow(false, at < n));
        }
        tools
    }
    // The host owns the pass, receipt and draft. The Bot's review builds
    // the same page header, pager and action strip used inside a chat.
    fn review_page(&mut self, opened: &Opened, can_send: bool) -> (El, Option<El>) {
        use koru_ai_ui::{ReviewArrow, ReviewPart as Part, ReviewRunFacts, ReviewSpec};
        let v = self.view;
        let l = self.lang;
        let w = |k| t(l, k);
        let a = opened.card.address;
        let item = &opened.card.item;
        let (source, face) = self.source(a);
        let subtitle = format!("{source} · {}", date(l, &v.zone, a.order.at_ms));
        let n = v.rows.as_ref().map_or(0, |r| total(r.total));
        let at = (v.previous_cards.len() as u64 + 1).min(n);
        let position = (n > 0).then(|| fill(w(AiFindCount), &[&number(l, at), &number(l, n)]));
        let routine = v
            .catalog
            .iter()
            .find(|r| Some(r.share.routine) == a.routine && !r.deleted);
        let next = routine
            .filter(|r| r.share.enabled)
            .and_then(|r| r.share.next_due_ms)
            .map(|ms| fill(w(BotsRoutineNextAt), &[&date(l, &v.zone, ms)]));
        let arrow = |part, enabled, label| ReviewArrow {
            part,
            enabled,
            name: w(label),
        };
        let mut decisions = vec![];
        let mut tools = vec![];
        if can_send {
            decisions.push((Part::Ok, w(BotsReviewOk).into(), !v.draft().has_text()));
            if item.revision > 0 {
                decisions.push((Part::RunAgain, w(BotsReviewRunAgain).into(), false));
            }
            tools.push(arrow(Part::Copy, true, AiReplyCopy));
            tools.push(arrow(Part::Save, true, BotsSave));
        }
        if v.seek.is_none() && v.problem.is_none() {
            decisions.push((Part::Skip, w(QueueNext).into(), false));
        }
        let action = |part| {
            Some(match part {
                Part::Previous => Action::PreviousCard,
                Part::Next => Action::NextCard,
                Part::Close => Action::Back,
                Part::Count => Action::Menu(a.bot?),
                Part::RunDetails => Action::RunDetails,
                Part::RoutineMetrics => Action::Metrics(a.routine?),
                Part::EditRoutine => Action::Edit(a.routine?),
                Part::Ok => Action::Done,
                Part::RunAgain => Action::Run,
                Part::Skip => Action::Next,
                Part::Copy => Action::CopyResult,
                Part::Save => Action::Save,
                _ => return None,
            })
        };
        let ready = v.seek.is_none() && v.pending.is_none() && v.problem.is_none();
        let spec = ReviewSpec {
            id: Uuid::from_u128(v.owner.as_u128() ^ u128::from(v.opening)),
            title: if item.name.trim().is_empty() {
                &source
            } else {
                &item.name
            },
            subtitle: Some(&subtitle),
            rtl: l.is_rtl(),
            next: next.as_deref(),
            run: opened.run.as_deref().map(|report| ReviewRunFacts {
                lang: l,
                report,
                open: v.menu == Some(Menu::RunDetails),
                turn: 0.,
            }),
            face: face.map(|id| (id, source.as_str())),
            needs_you: None,
            position: position.as_deref(),
            count_menu: a.bot.map(|_| w(BotsReviewCountMenu)),
            filter: None,
            arrows: vec![
                arrow(Part::Previous, ready && at > 1, BotsReviewPrevious),
                arrow(Part::Next, ready && at < n, BotsReviewNext),
            ],
            hint: None,
            footer_width: Some(self.width),
            tools: &tools,
            documents: &[],
            open: "",
            actions: &decisions,
            metrics: routine.map(|_| w(MetricsView)),
            edit: routine.map(|_| (w(DelegateScheduleEditTitle), w(DelegateScheduleEditTitle))),
            focused: decisions
                .iter()
                .map(|x| x.0)
                .chain(tools.iter().map(|x| x.part))
                .find(|p| action(*p) == v.focus),
            busy: false,
            page: Some(w(if v.returns_to_chat() {
                QueueBackChat
            } else {
                QueueBackInbox
            })),
        };
        crate::input_engine::with(|engine| {
            spec.elements(engine, self.width, |part, key| {
                if let Some(a) = action(part) {
                    self.controls.push((key, a));
                }
            })
        })
    }

    fn card(&mut self, opened: &Opened) -> El {
        let v = self.view;
        let l = self.lang;
        let w = |k| t(l, k);
        let address = opened.card.address;
        let item = &opened.card.item;
        let draft = v.draft();
        let retry = v.session.borrow().retries.contains_key(&Some(opened.id()));
        let can_send = v.problem.is_none()
            && v.pending.is_none()
            && !retry
            && v.seek.is_none()
            && !opened.settled;
        let shared = v.shared_review();
        let (mut header, shared_actions) = if shared {
            self.review_page(opened, can_send)
        } else {
            (self.card_header(opened), None)
        };
        if !shared
            && !v.floating
            && v.attached.is_none()
            && !opened.settled
            && let Some(id) = address.routine
            && let Some(info) = v
                .catalog
                .iter()
                .find(|r| r.share.routine == id && !r.deleted)
        {
            let (metrics, mw) = self.action(Action::Metrics(id), w(MetricsView).into());
            let (edit, ew) = self.action(Action::Edit(id), w(DelegateScheduleEditTitle).into());
            let width = mw + ew + px(Space::S2);
            let mut links = col("Routine links").gap(Space::S1);
            if info.share.enabled
                && let Some(at) = info.share.next_due_ms
            {
                let next = note(fill(w(BotsRoutineNextAt), &[&date(l, &v.zone, at)]));
                links = links.child(next);
            }
            links = if width <= self.width {
                links.child(across(l, "Routine actions", vec![metrics, edit]))
            } else {
                links.child(metrics).child(edit)
            };
            header = if width + 280. <= self.width {
                across(
                    l,
                    "Routine heading",
                    vec![
                        header.fill(),
                        links.w(Length::Runtime(width, "routine links")),
                    ],
                )
            } else {
                col("Routine heading")
                    .gap(Space::S1)
                    .child(header)
                    .child(links)
            };
        }
        let mut body = col("Waiting card").gap(Space::S3);
        if let Some(top) = self.header.take() {
            self.header = Some(top.child(header));
        } else {
            body = body.pad_top(Space::S3).child(header);
        }
        let mut footer = vec![];
        let pause = item.room_hop_pause.as_ref().filter(|p| {
            matches!(opened.id(), CardId::Pause{thread,target} if p.thread==thread && p.target==target)
        });
        let description = if opened.settled {
            w(QueueAlready).to_owned()
        } else if let Some(q) = &item.question {
            match &q.prompt {
                thread::Prompt::Questions { questions, .. } => questions
                    .iter()
                    .map(|q| q.question.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
                thread::Prompt::Approval {
                    summary, detail, ..
                } => format!("{} {}", summary, detail.as_deref().unwrap_or_default()),
            }
        } else if let Some(pause) = pause {
            w(RoomChatPause).replace("{count}", &number(l, pause.hop_count))
        } else if let Some(failed) = &item.failed_start {
            failed.reason.clone()
        } else {
            opened.text.clone()
        };
        body = body
            .id(Id::surface("waiting", "body"))
            .semantics(Role::Group)
            .name_text(description.clone());
        if opened.settled {
            body = body.child(title(w(QueueAlready)));
            if draft.has_text() {
                for (i, f) in v.inputs.iter().enumerate() {
                    if draft.values.get(&i).is_none_or(|s| s.is_empty()) {
                        continue;
                    }
                    let secret = matches!(item.question.as_ref().map(|q|&q.prompt),Some(thread::Prompt::Questions{questions,..}) if questions.get(i).is_some_and(|q|q.secret));
                    body = body.child(
                        text(if secret {
                            "••••".to_owned()
                        } else {
                            f.borrow().value()
                        })
                        .wrap(),
                    );
                }
                if v.copying.is_none() {
                    footer.push((Action::Copy, w(AiReplyCopy).into()));
                    footer.push((Action::Discard, w(QueueDiscard).into()));
                }
            }
        } else if let Some(q) = item.question.as_ref() {
            if let Some(peer) = &q.peer
                && peer != &item.name
            {
                body = body.child(note(peer.clone()));
            }
            let available = actions::answerable(q);
            if !available {
                body = body.child(note(w(QueueUnavailable)));
            }
            let can_send = can_send && available;
            match &q.prompt {
                thread::Prompt::Approval {
                    summary,
                    detail,
                    choices,
                } => {
                    body = body.child(title(summary.clone()));
                    if let Some(detail) = detail {
                        body = body.child(text(detail.clone()).wrap());
                    }
                    if can_send {
                        if choices.is_empty() {
                            footer.push((Action::Decide(0), w(AiToolApprove).into()));
                            footer.push((Action::Decide(1), w(AiAgentReject).into()));
                        } else {
                            for (i, c) in choices.iter().enumerate() {
                                footer.push((Action::Decide(i), c.label.clone()));
                            }
                        }
                    }
                }
                thread::Prompt::Questions { questions, .. } => {
                    for (i, q) in questions.iter().enumerate() {
                        if !q.header.is_empty() {
                            body = body.child(note(q.header.clone()));
                        }
                        body = body.child(title(q.question.clone()));
                        if can_send && !q.secret {
                            for (j, o) in q.options.iter().enumerate() {
                                let label = if draft.options.get(&i) == Some(&j) {
                                    format!("✓ {}", o.label)
                                } else {
                                    o.label.clone()
                                };
                                body = body.child(self.button(Action::Option(i, j), label));
                            }
                        }
                        if q.takes_text() && can_send {
                            body = body.child(self.field(i, &q.question));
                        }
                    }
                    if can_send && v.request_action(Action::Reply).is_some() {
                        footer.push((Action::Reply, w(AiComposerSend).into()));
                    }
                }
            }
        } else if let Some(failed) = &item.failed_start {
            body = body.child(text(failed.reason.clone()).wrap());
            if can_send {
                footer.push((Action::RetryStart, w(BotsRetry).into()));
                footer.push((Action::Stop, w(AiComposerStop).into()));
            }
        } else if matches!(opened.id(), CardId::Pause { .. }) {
            body = body.child(text(description).wrap());
            if can_send {
                let label = pause.map_or_else(
                    || w(Continue).to_owned(),
                    |p| w(RoomChatContinue).replace("{count}", &number(l, p.hop_limit)),
                );
                footer.push((Action::Continue, label));
                footer.push((Action::Stop, w(RoomChatStop).into()));
            }
        } else {
            body = body.child(if v.attached.is_some() {
                text(opened.text.clone()).wrap()
            } else {
                crate::input_engine::with(|engine| {
                    v.review_body.borrow_mut().element(
                        engine,
                        item.occurrence,
                        &opened.text,
                        self.width,
                    )
                })
            });
            if let Some(c) = &item.shown_card {
                body = body.child(title(c.title.clone()));
                if let Some(context) = &c.body {
                    body = body.child(text(context.clone()).wrap());
                }
                for d in &c.documents {
                    body =
                        body.child(self.button(Action::OpenDocument(d.document), d.label.clone()));
                }
                if let Some(d) = &c.draft {
                    body = body.child(text(d.text.clone()).wrap());
                    if can_send && d.editable {
                        body = body.child(self.button(Action::UseDraft, w(BotsReviewEditDraft)));
                    }
                }
                if can_send {
                    for (i, a) in c.actions.iter().enumerate() {
                        body = body.child(self.button(Action::Decide(i), a.label.clone()));
                    }
                }
            }
            if can_send {
                footer.push((Action::Done, w(BotsReviewOk).into()));
                if item.revision > 0 {
                    footer.push((Action::Run, w(BotsReviewRunAgain).into()));
                }
            }
        }
        if v.attached.is_none() && v.seek.is_none() && v.problem.is_none() {
            footer.push((Action::Next, w(QueueNext).into()));
        }
        let result = matches!(opened.id(), CardId::Result(_)) && can_send;
        if result {
            if v.attached.is_none() {
                footer.push((Action::CopyResult, w(AiReplyCopy).into()));
            }
            footer.push((Action::Save, w(BotsSave).into()));
        }
        if v.attached.is_none() && address.bot.is_some() && !address.room {
            footer.push((Action::OpenThread, w(BotsReviewBackToThread).into()));
        }
        let mut bottom = col("Review footer").gap(if v.floating { Space::S3 } else { Space::S2 });
        let has_actions = !footer.is_empty();
        if shared {
            bottom = bottom.children(shared_actions);
        } else if has_actions {
            bottom = bottom
                .child(divider(Line::Divider))
                .child(self.actions("Card actions", footer));
        }
        if result {
            let placeholder = if v.floating {
                fill(w(QueueReplyTo), &[&self.source(address).0])
            } else if v.attached.is_none() {
                fill(w(BotsReviewComposerPlaceholder), &[&self.source(address).0])
            } else {
                w(AiReplyReply).into()
            };
            let field = self.field(0, &placeholder);
            if v.floating || shared {
                bottom = bottom.child(self.review_reply(field, draft.has_text(), address));
            } else if draft.has_text() {
                let (send, width) = self.action(Action::Reply, w(AiComposerSend).into());
                bottom = bottom.child(if width + 150. <= self.width {
                    across(l, "Reply composer", vec![field.fill(), send])
                } else {
                    col("Reply composer")
                        .gap(Space::S2)
                        .child(field)
                        .child(send)
                });
            } else {
                bottom = bottom.child(field);
            }
        }
        if result && v.attached.is_none() && v.viewport.1 >= 360. && self.width >= 260. {
            self.footer = Some(
                bottom
                    .w(Length::Runtime(self.width, "review column"))
                    .pad_bottom(Space::S3),
            );
        } else if has_actions || result {
            body = body.child(bottom);
        }
        body
    }
    fn count(&self, rows: &Rows) -> Count {
        let v = self.view;
        let Some(waiting) = v.snapshot.as_ref().and_then(|s| s.waiting.as_ref()) else {
            return rows.total;
        };
        match v.root {
            Some(id) => waiting
                .groups
                .iter()
                .find(|g| g.bot == Some(id))
                .map_or(rows.total, |g| g.count),
            None => waiting.total,
        }
    }
    fn list_header(&mut self) -> El {
        let l = self.lang;
        let v = self.view;
        let name = v
            .root
            .and_then(|id| {
                v.snapshot
                    .as_ref()?
                    .bots
                    .iter()
                    .find(|b| b.id.as_uuid() == id)
            })
            .map(|bot| bot.config.name.as_str())
            .unwrap_or_else(|| t(l, QueueInbox));
        let heading = page_title(name)
            .id(Id::surface("waiting", "title"))
            .semantics(Role::Heading)
            .name_text(name.to_owned());
        let mut page = col("Queue heading").gap(Space::S4);
        if v.root.is_some() {
            return page.child(heading);
        }
        let heading = if v.supports_history() {
            let today = history::local_day(&v.zone);
            self.dated_heading(heading, today, today, Action::ViewHistory)
        } else {
            heading
        };
        let mut parts = vec![
            icon(icons::SEARCH, IconSize::S)
                .decorative()
                .ink(Ink::Secondary),
            self.field(0, t(l, QueueSearch)).fill(),
        ];
        if !v.search.borrow().raw_text().is_empty() {
            parts.push(
                self.nav_action(
                    Action::ClearSearch,
                    t(l, QueueClearSearch).into(),
                    vec![
                        icon(icons::WINDOW_CLOSE, IconSize::S)
                            .decorative()
                            .ink(Ink::Secondary),
                    ],
                )
                .pad_x(Space::S1_5),
            );
        }
        let field = across(l, "Search Inbox", parts)
            .gap(Space::S0_5)
            .pad_x(Space::S2)
            .radius(Radius::M)
            .bg(Surface::Raised);
        let search = col("Inbox search border")
            .radius(Radius::M)
            .pad(Space::Px(1.))
            .bg(if v.focus == Some(Action::Input(0)) {
                Surface::Selected
            } else {
                Surface::Chip
            })
            .child(field);
        page = if v.floating && !v.supports_history() {
            page.child(search)
        } else if self.width >= 810.
            || (!v.supports_history()
                && self.width >= 300.
                && (self.width >= 470. || name.len() <= 10))
        {
            page.child(across(
                l,
                "Inbox title",
                vec![
                    heading.fill(),
                    search.w(Length::Runtime(
                        (self.width * 0.60).min(246.),
                        "Inbox search width",
                    )),
                ],
            ))
        } else {
            page.child(heading).child(search)
        };
        page
    }

    fn tree(&mut self) -> El {
        let v = self.view;
        let l = self.lang;
        let w = |k| t(l, k);
        let mut page = col("Queue column")
            .gap(Space::S3)
            .w(Length::Runtime(self.width, "queue reading width"));
        if let Some(problem) = v.problem {
            page = page
                .child(title(w(match problem {
                    Problem::Offline => BotsQueueOffline,
                    Problem::Update => BotsUpdateRequired,
                    Problem::Denied => BotsNoAccess,
                    Problem::Older => BotsQueueRestart,
                })))
                .child(self.actions(
                    "Retry connection",
                    vec![(Action::Reload, w(BotsRetry).into())],
                ));
            if problem != Problem::Offline {
                return page;
            }
        }
        if let Some(history) = &v.history
            && (!history.from_live || v.problem.is_some())
        {
            return page.child(self.history(history));
        }
        if !v.shared_review() && !v.floating && v.attached.is_none() && v.current.is_some() {
            page = page.child(self.navigation());
        }
        // Clearing a group must not insert a banner above the Inbox and
        // shift every hit target. Keep the receipt below the list instead.
        let list_clear = v.at_inbox_root() && v.quiet_inbox() && v.rows.is_some();
        if let Some(ask) = v.notice
            && !(list_clear && ask == QueueCleared)
        {
            page = page.child(note(w(ask)));
        }
        let retry_id = {
            let s = v.session.borrow();
            if let Some(id) = v.id()
                && let Some(p) = s.retries.get(&Some(id))
            {
                Some(p.id)
            } else if v.attached.is_none() {
                s.retries.get(&None).map(|p| p.id)
            } else {
                None
            }
        };
        if let Some(id) = retry_id
            && v.pending.is_none()
            && v.problem.is_none()
        {
            page = page.child(self.actions(
                "Retry request",
                vec![(Action::Retry(id), w(BotsRetry).into())],
            ));
        }
        if v.attached.is_none()
            && let Some(rows) = v.rows.as_ref()
        {
            if v.current.is_none() && (v.seek.is_none() || v.opening_from_list()) {
                if v.quiet_inbox() && v.problem.is_none() {
                    page = self.sections(page, rows);
                } else {
                    page = page.child(self.list_header());
                    if total(self.count(rows)) > 0 {
                        let n = total(rows.total);
                        let review = (v.problem.is_none() && n > 0).then(|| {
                            self.action(Action::Start, fill(w(QueueGo), &[&number(l, n)]))
                        });
                        page = page.child(self.chips(review));
                    }
                    if v.problem.is_none() {
                        page = page.child(self.list(rows, true));
                    }
                }
            }
        }
        if let Some(c) = &v.current {
            if v.floating {
                if c.card.address.bot.is_none() {
                    let mut parts = vec![spacer()];
                    parts.extend(self.pager(c));
                    page = page.child(across(l, "Card navigation", parts));
                }
                // On short windows keep the heading reachable by scrolling it with the result.
                if v.viewport.1 >= 460.
                    && self.width >= 260.
                    && matches!(c.id(), CardId::Result(_))
                    && v.problem.is_none()
                    && v.notice.is_none()
                    && v.pending.is_none()
                {
                    self.header = Some(page.pad_top(Space::S1));
                    page =
                        col("Result content").w(Length::Runtime(self.width, "queue reading width"));
                }
            }
            page = page.child(self.card(c));
        }
        if list_clear && v.notice == Some(QueueCleared) {
            page = page.child(note(w(QueueCleared)));
        }
        if !v.opening_from_list()
            && v.problem.is_none()
            && (v.seek.is_some()
                || (v.rows.is_none() && v.current.is_none())
                || v.pending.is_some())
        {
            page = page.child(note(w(BotsLoading)));
        }
        page
    }
}

impl QueueView {
    // Consume the pending change only when the next card or the end
    // of the review is known. A later refresh must not repeat it.
    pub(super) fn show_transition(&mut self) {
        let Some((name, count)) = self.transition.take() else {
            return;
        };
        let lang = crate::format::lang();
        let mut message = if count == 0 {
            fill(t(lang, QueueFinished), &[&name])
        } else {
            fill(t(lang, QueueLeft), &[&number(lang, count), &name])
        };
        if let Some(next) = self.chips.iter().find(|c| Some(c.filter) == self.filter) {
            message.push(' ');
            message.push_str(&fill(
                t(lang, QueueUpNext),
                &[&Page::chip_label(lang, next)],
            ));
        }
        let now = Instant::now();
        let toast = koru_ui::Toast::new(message, None, now).without_close();
        let due = toast.deadline(now).unwrap_or(now);
        self.transition_toast = Some((toast, due));
    }

    fn content_scroll(&self) -> f32 {
        if self.menu.is_some() {
            self.menu_scroll
        } else {
            self.scroll
        }
    }

    pub(super) fn popup_elements(
        &self,
        lang: Lang,
        menu: Menu,
        width: f32,
    ) -> (El, Vec<(Id, Action)>) {
        let mut page = Page {
            view: self,
            lang,
            width: (width - 12.).max(0.),
            controls: vec![],
            header: None,
            footer: None,
        };
        let body = page.menu(menu);
        let tree = scroll_y("Queue popover")
            .id(LIST)
            .scrollbar()
            .offset(self.scroll)
            .pad(Space::S1_5)
            .fill()
            .child(body);
        (tree, page.controls)
    }

    pub(super) fn elements(&self, lang: Lang) -> (El, Vec<(Id, Action)>) {
        let padding = if self.viewport.0 < 600. && (!self.floating || self.current.is_none()) {
            Space::S2
        } else {
            Space::S4
        };
        let mut page = Page {
            view: self,
            lang,
            width: (self.viewport.0 - 2. * px(padding)).clamp(0., koru_ai_ui::CONTENT_MAX_W),
            controls: vec![],
            header: None,
            footer: None,
        };
        let content = page.tree();
        let tree = scroll_y("Inbox")
            .id(LIST)
            .scrollbar()
            .offset(self.content_scroll())
            .fill()
            .items_center()
            .pad(padding)
            .pad_top(if self.floating {
                Space::S2
            } else if self.viewport.0 >= 600. {
                Space::S7
            } else {
                padding
            })
            .child(content);
        let tree = if page.header.is_some() || page.footer.is_some() {
            let mut review = col("Inbox review").fill().items_center();
            if let Some(header) = page.header {
                review = review.child(header);
            }
            review = review.child(tree);
            if let Some(footer) = page.footer {
                review = review.child(footer);
            }
            review
        } else {
            tree
        };
        (tree, page.controls)
    }
}
