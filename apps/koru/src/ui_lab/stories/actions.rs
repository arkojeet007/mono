// SPDX-License-Identifier: MPL-2.0

//! **The shared action widgets on the stage**: the icon button, the button
//! group, the split button and the copy affordance.
//!
//! ```text
//! Component under test
//!   button                            icon_button::draw_focused: one, pressed and counted
//!   minimize · maximize · close       ButtonGroup: the caption's cluster, each an IconButton
//!   action · menu                     SplitButton: two targets in one pill
//!   copy                              CopyAffordance: the icon that confirms
//! ```
//!
//! **Nothing here reaches outside the Lab.** The copy affordance's own
//! `click` writes the system clipboard, so the story never calls it: a
//! press runs `confirm`, the half of `click` that shows the check, and the
//! text that would have been copied is kept in the story and shown under
//! the icon.

use std::time::Instant;

use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{icons, theme};
use koru_i18n::Key;
use koru_ui::CopyAffordance;
use koru_ui::button_group::{self, ButtonGroup};
use koru_ui::icon_button::{self, IconButton, Metrics, State, Tone};
use koru_ui::split_button::{SplitButton, SplitTone};

use super::{Canvas, Part, PartRole, Pointed, Widget, presses_line, text};
use crate::ui_lab::registry::{self, Control};
use crate::ui_lab::story::WidgetStory;

// One real header and one inert, retained body. The Lab never activates
// a ChatSurface, subscribes to a hub or dispatches an answer.
use crate::bots::queue::small::CardSample;
use crate::ui_lab::story::{OptionLabel, StoryOption, Value};
use koru_ai_ui::small_chat::{Control as Nav, Header, Host, KoruSmallChat, Specimen};
use koru_i18n::Lang;

// Both samples call the production element builders and derive hits from
// their measured frames. They never start the Bot service.
pub(super) struct ThreadRowStory;
impl ThreadRowStory {
    const PARTS: [&'static str; 6] = [
        "Main", "Waiting", "Working", "Assigned", "Unread", "Results",
    ];
    fn layout(
        story: &WidgetStory,
        engine: &mut TextEngine,
        area: Rect,
        pointed: Pointed,
    ) -> (El, Frame) {
        use koru_ai_core::bots::{
            references::ReferenceOrigin,
            threads::{Row, State as Activity},
        };
        let l = koru_i18n::current();
        let wide = story.choice(Control::Size) != 0;
        let mut list = el::col("Thread states").gap(theme::Space::S1);
        for i in 0..Self::PARTS.len() {
            let data = Row {
                thread: uuid::Uuid::from_u128(i as u128 + 1),
                bot: None,
                room: false,
                kind: match i {
                    0 => "main",
                    5 => "routine",
                    _ => "chat",
                }
                .into(),
                title: match i {
                    0 => text(Key::ThreadMain),
                    3 => story.text(Control::Label),
                    5 => text(Key::BotsRoutine),
                    _ => text(Key::BotsConversations),
                }
                .to_owned(),
                state: match i {
                    1 => Activity::NeedsYou,
                    2 => Activity::Working,
                    _ => Activity::Quiet,
                },
                origin: (i == 3 || i == 4).then(|| ReferenceOrigin {
                    workspace_id: uuid::Uuid::nil(),
                    entity_kind: if i == 3 { "document" } else { "task" }.into(),
                    document_id: None,
                    node_id: None,
                    title_snapshot: text(Key::AssignTimeline).to_owned(),
                }),
                page_name: None,
                result_count: if i == 5 { 2 } else { 0 },
                activity_ms: 1,
                newest_reply: None,
            };
            list = list.child(
                koru_chats_ui::inbox::ThreadRow {
                    key: sample_id(i),
                    lang: l,
                    title: &data.title,
                    source: wide.then(|| text(Key::BotsTitle)),
                    activity: Some(&data),
                    time: text(Key::TimeNow),
                    selected: story.held.chosen.unwrap_or(3) == i,
                    unread: i == 4,
                }
                .element(None, None),
            );
        }
        let frame = list.layout(
            engine,
            &mut Default::default(),
            area,
            FrameCx::root().with_interaction(el::Interaction {
                hot: pointed.hovered.map(sample_id),
                focused: pointed.focused.map(sample_id),
                pressed: None,
            }),
        );
        (list, frame)
    }
}
impl Widget for ThreadRowStory {
    fn id(&self) -> &'static str {
        registry::THREAD_ROW_STORY
    }
    fn options(&self, c: Control) -> Option<Vec<StoryOption>> {
        if c != Control::Size {
            return None;
        }
        SmallChatStory.options(c)
    }
    fn sample(&self, c: Control) -> Option<Key> {
        (c == Control::Label).then_some(Key::BotsNewConversation)
    }
    fn size(&self, story: &WidgetStory, _: &mut TextEngine, room: f32) -> (f32, f32) {
        (
            room.min(if story.choice(Control::Size) == 0 {
                248.
            } else {
                480.
            }),
            344.,
        )
    }
    fn parts(&self, story: &WidgetStory, engine: &mut TextEngine, rect: Rect) -> Vec<Part> {
        let (_, f) = Self::layout(story, engine, rect, Pointed::default());
        Self::PARTS
            .into_iter()
            .enumerate()
            .filter_map(|(i, part)| {
                let n = f.node(sample_id(i))?;
                let el::Name::Text(name) = n.label.as_ref()? else {
                    return None;
                };
                Some(
                    Part::button(part, n.rect, name)
                        .role(PartRole::Radio(story.held.chosen.unwrap_or(3) == i)),
                )
            })
            .collect()
    }
    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        let (tree, frame) = Self::layout(story, canvas.engine, rect, pointed);
        frame.paint(&tree, canvas.scene, canvas.root, canvas.engine);
    }
    fn press(&self, story: &mut WidgetStory, part: usize) -> bool {
        if part >= Self::PARTS.len() {
            return false;
        }
        story.held.chosen = Some(part);
        true
    }
    fn result(&self, story: &WidgetStory) -> Option<String> {
        Some(
            text(
                [
                    Key::ThreadMain,
                    Key::AssignmentNeedsYou,
                    Key::AssignmentWorking,
                    Key::AssignTimeline,
                    Key::ChatsStatusUnread,
                    Key::BotsRoutine,
                ][story.held.chosen.unwrap_or(3)],
            )
            .into(),
        )
    }
}
pub(super) struct ImportanceStory;
pub(super) struct DateStory;

use koru_draw::el::{self, El, Frame, FrameCx};
use koru_ui::date_grid::{Control as DateControl, DateGrid, Options};

fn sample_id(index: usize) -> el::Key {
    el::Key::model(index as u128, "sample-control")
}

impl ImportanceStory {
    fn layout(
        story: &WidgetStory,
        engine: &mut TextEngine,
        rect: Rect,
        pointed: Pointed,
    ) -> (El, Frame, Vec<String>) {
        let compact = story.choice(Control::Size) == 0;
        let mut tree = el::col("Routine importance").gap(theme::Space::S2);
        let mut names = vec![];
        for (i, level) in koru_ai_ui::importance::LEVELS.into_iter().enumerate() {
            let (option, name) = koru_ai_ui::importance::option(
                koru_i18n::current(),
                level,
                story.held.chosen.unwrap_or(1) == i,
                pointed.focused == Some(i),
                pointed.hovered == Some(i),
                compact,
            );
            tree = tree.child(option.id(sample_id(i)).hit());
            names.push(name);
        }
        let frame = tree.layout(engine, &mut Default::default(), rect, FrameCx::root());
        (tree, frame, names)
    }
}

impl Widget for ImportanceStory {
    fn id(&self) -> &'static str {
        registry::IMPORTANCE_STORY
    }
    fn options(&self, c: Control) -> Option<Vec<StoryOption>> {
        SmallChatStory.options(c)
    }
    fn opens_at(&self, _: Control) -> usize {
        1
    }
    fn size(&self, story: &WidgetStory, _: &mut TextEngine, room: f32) -> (f32, f32) {
        if story.choice(Control::Size) == 0 {
            (room.min(240.), 180.)
        } else {
            (room.min(460.), 300.)
        }
    }
    fn parts(&self, story: &WidgetStory, engine: &mut TextEngine, rect: Rect) -> Vec<Part> {
        let (_, frame, names) = Self::layout(story, engine, rect, Pointed::default());
        names
            .into_iter()
            .enumerate()
            .filter_map(|(i, name)| {
                Some(
                    Part::button(
                        ["High", "Normal", "Low"][i],
                        frame.node(sample_id(i))?.rect,
                        name,
                    )
                    .role(PartRole::Radio(story.held.chosen.unwrap_or(1) == i)),
                )
            })
            .collect()
    }
    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        let (tree, frame, _) = Self::layout(story, canvas.engine, rect, pointed);
        frame.paint(&tree, canvas.scene, canvas.root, canvas.engine);
    }
    fn press(&self, story: &mut WidgetStory, part: usize) -> bool {
        if part >= 3 {
            return false;
        }
        story.held.chosen = Some(part);
        true
    }
    fn result(&self, story: &WidgetStory) -> Option<String> {
        Some(koru_ai_ui::importance::label(
            koru_i18n::current(),
            koru_ai_ui::importance::LEVELS[story.held.chosen.unwrap_or(1)],
        ))
    }
}

impl DateStory {
    fn days() -> [chrono::NaiveDate; 4] {
        [(10, 13), (10, 14), (12, 15), (12, 16)]
            .map(|(m, d)| chrono::NaiveDate::from_ymd_opt(2026, m, d).unwrap())
    }
    fn tree(story: &WidgetStory, pointed: Pointed) -> (El, Vec<(DateControl, usize)>) {
        let days = Self::days();
        let selected = days[story.held.chosen.unwrap_or(3)];
        let grid = DateGrid::bare(selected)
            .with_options(Options {
                earliest: Some(days[0]),
                latest: Some(days[3]),
                arrows: true,
                days: Some(days.into_iter().collect()),
            })
            .with_day_markers(selected, days[3]);
        let mut controls = vec![];
        let mut tree = |focus, hot| {
            controls.clear();
            let el = grid.elements(koru_i18n::current(), focus, hot, |control| {
                let k = sample_id(controls.len());
                let target = grid.target(control).unwrap();
                controls.push((control, days.iter().position(|d| *d == target).unwrap()));
                k
            });
            (el, controls.clone())
        };
        let (el, parts) = tree(None, None);
        let control = |i: Option<usize>| i.and_then(|i| parts.get(i).map(|p| p.0));
        if pointed.focused.is_some() || pointed.hovered.is_some() {
            tree(control(pointed.focused), control(pointed.hovered))
        } else {
            (el, parts)
        }
    }
}
impl Widget for DateStory {
    fn id(&self) -> &'static str {
        registry::CALENDAR_STORY
    }
    fn options(&self, c: Control) -> Option<Vec<StoryOption>> {
        SmallChatStory.options(c)
    }
    fn size(&self, story: &WidgetStory, _: &mut TextEngine, room: f32) -> (f32, f32) {
        (
            room.min(if story.choice(Control::Size) == 0 {
                235.
            } else {
                295.
            }),
            265.,
        )
    }
    fn parts(&self, story: &WidgetStory, engine: &mut TextEngine, rect: Rect) -> Vec<Part> {
        let (el, parts) = Self::tree(story, Pointed::default());
        let frame = el.layout(engine, &mut Default::default(), rect, FrameCx::root());
        parts
            .into_iter()
            .enumerate()
            .filter_map(|(i, (control, d))| {
                let node = frame.node(sample_id(i))?;
                let el::Name::Text(label) = node.label.as_ref()? else {
                    return None;
                };
                let name = match control {
                    DateControl::Previous => "Previous",
                    DateControl::Next => "Next",
                    DateControl::Day(_) => {
                        ["EarlierTuesday", "EarlierWednesday", "Tuesday", "Today"][d]
                    }
                };
                Some(Part::button(name, node.rect, label.clone()))
            })
            .collect()
    }
    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        let (tree, _) = Self::tree(story, pointed);
        let frame = tree.layout(
            canvas.engine,
            &mut Default::default(),
            rect,
            FrameCx::root(),
        );
        frame.paint(&tree, canvas.scene, canvas.root, canvas.engine);
    }
    fn press(&self, story: &mut WidgetStory, part: usize) -> bool {
        let (_, parts) = Self::tree(story, Pointed::default());
        let Some((control, d)) = parts.get(part) else {
            return false;
        };
        story.held.chosen = Some(*d);
        if let DateControl::Day(date) = control {
            story.held.note = Some(date.to_string());
        } else {
            story.set_cursor(0);
        }
        true
    }
    fn result(&self, story: &WidgetStory) -> Option<String> {
        story.held.note.clone()
    }
}

/// Paint the shared icon in place. A click changes its open state without
/// creating a window, installing a native region or starting a listener.
pub(super) struct BubbleStory;
impl Widget for BubbleStory {
    fn id(&self) -> &'static str {
        registry::FLOATING_STORY
    }
    fn options(&self, c: Control) -> Option<Vec<StoryOption>> {
        (c == Control::Style).then(|| {
            [
                ("Quiet", Key::BotsTitle),
                ("Unread", Key::ChatsStatusUnread),
                ("Waiting", Key::ChatsStatusNeedsYou),
                ("Working", Key::ChatsStatusWorking),
                ("Offline", Key::SyncOffline),
                ("Read", Key::QueueRead),
                ("Answer", Key::QueueAnswer),
            ]
            .into_iter()
            .map(|(part, key)| StoryOption {
                part,
                label: if matches!(key, Key::QueueRead | Key::QueueAnswer) {
                    OptionLabel::Literal(koru_i18n::fill(text(key), &["3"]))
                } else {
                    OptionLabel::Key(key)
                },
                selected: false,
            })
            .collect()
        })
    }
    fn size(&self, _: &WidgetStory, _: &mut TextEngine, room: f32) -> (f32, f32) {
        let side = room.min(koru_chats_ui::bubble::SIZE);
        (side, side)
    }
    fn parts(&self, _: &WidgetStory, _: &mut TextEngine, r: Rect) -> Vec<Part> {
        vec![Part::button("Bubble", r, text(Key::FloatChatBots))]
    }
    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        let state = story.choice(Control::Style);
        let tree = koru_chats_ui::bubble::Bubble {
            rtl: koru_i18n::current().is_rtl(),
            count: match state {
                2 => Some("17".into()),
                5 | 6 => Some("3".into()),
                _ => None,
            },
            faces: if matches!(state, 3 | 5 | 6) {
                [(3, text(Key::BotsTitle).to_string())].into()
            } else {
                Default::default()
            },
            room: None,
            pose: if state == 3 {
                koru_draw::face::FacePose::at(480, 3)
            } else {
                Default::default()
            },
            unread: state == 1,
            stale: state == 4,
            hover: pointed.hovered == Some(0) || pointed.focused == Some(0),
            hover_progress: None,
            open: story.flag(Control::Selected),
        }
        .element(text(Key::FloatChatBots).into());
        let frame = tree.layout(
            canvas.engine,
            &mut Default::default(),
            rect,
            FrameCx::root(),
        );
        frame.paint(&tree, canvas.scene, canvas.root, canvas.engine);
    }
    fn press(&self, story: &mut WidgetStory, part: usize) -> bool {
        if part != 0 {
            return false;
        }
        story.set(
            Control::Selected,
            Value::Flag(!story.flag(Control::Selected)),
        );
        true
    }
    fn result(&self, story: &WidgetStory) -> Option<String> {
        Some(
            text(if story.flag(Control::Selected) {
                Key::ViewerClose
            } else {
                Key::FloatChatBots
            })
            .into(),
        )
    }
}

pub(super) struct SmallChatStory;

pub(crate) struct ChatCache {
    lang: Lang,
    appearance: (&'static str, theme::themes::Contrast),
    chat: Specimen,
    approval: CardSample,
    shell: KoruSmallChat,
}

impl SmallChatStory {
    fn with<R>(story: &WidgetStory, f: impl FnOnce(&mut ChatCache) -> R) -> R {
        let lang = koru_i18n::current();
        let header = Header {
            host: if story.choice(Control::Style) == 0 {
                Host::Desktop { can_float: true }
            } else {
                Host::Page {
                    output: Some(text(Key::ArtifactsTitle).to_owned()),
                }
            },
            title: story.text(Control::Label).to_owned(),
            bot: text(Key::BotsTitle).into(),
            avatar: 1,
            room_avatar: None,
            status: text(Key::AssignmentNeedsYou).into(),
            ink: theme::Ink::Secondary,
        };
        let mut cache = story.small_chat.borrow_mut();
        let appearance = (theme::themes::active().key, theme::themes::contrast());
        if cache
            .as_ref()
            .is_some_and(|c| c.lang != lang || c.appearance != appearance)
        {
            *cache = None;
        }
        let c = cache.get_or_insert_with(|| {
            Box::new(ChatCache {
                lang,
                appearance,
                chat: Specimen::new(lang),
                approval: CardSample::new(lang),
                shell: KoruSmallChat::new(header.clone()),
            })
        });
        c.shell.update(header);
        if c.shell.showing_card() != story.flag(Control::Pending) {
            c.shell.enter(story.flag(Control::Pending));
        }
        f(c)
    }
    fn decision(i: usize) -> (&'static str, &'static str) {
        if i == 0 {
            ("approve", text(Key::AiToolApprove))
        } else {
            ("reject", text(Key::AiAgentReject))
        }
    }
}

impl Widget for SmallChatStory {
    fn id(&self) -> &'static str {
        registry::SMALL_CHAT_STORY
    }
    fn sample(&self, c: Control) -> Option<Key> {
        (c == Control::Label).then_some(Key::BotsTitle)
    }
    fn options(&self, c: Control) -> Option<Vec<StoryOption>> {
        let options = match c {
            Control::Style => [
                ("Desktop", Key::SmallChatDesktop),
                ("Page", Key::SmallChatPage),
            ],
            Control::Size => [
                ("Narrow", Key::SettingsNarrow),
                ("Wide", Key::SmallChatWide),
            ],
            _ => return None,
        };
        Some(
            options
                .into_iter()
                .map(|(part, key)| StoryOption {
                    part,
                    label: OptionLabel::Key(key),
                    selected: false,
                })
                .collect(),
        )
    }
    fn size(&self, story: &WidgetStory, _: &mut TextEngine, room: f32) -> (f32, f32) {
        let width: f32 = if story.choice(Control::Size) == 0 {
            320.
        } else {
            460.
        };
        (width.min(room), 360.)
    }
    fn parts(&self, story: &WidgetStory, engine: &mut TextEngine, rect: Rect) -> Vec<Part> {
        Self::with(story, |c| {
            c.shell.layout(engine, rect, c.lang);
            let mut parts = c
                .shell
                .controls()
                .iter()
                .map(|b| Part::button(b.control.part(), b.rect, &b.name))
                .collect::<Vec<_>>();
            if c.shell.showing_card()
                && let Some(body) = c.shell.body()
            {
                for (index, r) in c.approval.parts(c.lang, body) {
                    let (name, word) = Self::decision(index);
                    parts.push(Part::button(name, r, word));
                }
            }
            parts
        })
    }
    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        Self::with(story, |c| {
            let shell = &mut c.shell;
            shell.layout(canvas.engine, rect, c.lang);
            shell.release_keyboard();
            if let Some(b) = pointed.focused.and_then(|i| shell.controls().get(i)) {
                shell.activate(b.key, false);
            }
            let pos = pointed
                .hovered
                .and_then(|i| shell.controls().get(i))
                .map(|b| (b.rect.x + 1., b.rect.y + 1.))
                .unwrap_or((-1., -1.));
            shell.hover(pos.0, pos.1);
            let n = shell.controls().len();
            shell.paint(
                canvas.scene,
                canvas.root,
                canvas.engine,
                c.lang,
                |scene, root, r| {
                    if shell.showing_card() {
                        c.approval.paint(
                            scene,
                            root,
                            c.lang,
                            r,
                            pointed.hovered.and_then(|i| i.checked_sub(n)),
                            pointed.focused.and_then(|i| i.checked_sub(n)),
                        );
                    } else {
                        c.chat.paint(scene, root, r);
                    }
                },
            );
        });
    }
    fn press(&self, story: &mut WidgetStory, part: usize) -> bool {
        let action = Self::with(story, |c| {
            let shell = &mut c.shell;
            if let Some(b) = shell.controls().get(part) {
                let (key, name) = (b.key, b.name.clone());
                shell.activate(key, true);
                let action = shell.take_request()?;
                Some((name, action == Nav::Back))
            } else if shell.showing_card() {
                let i = part - shell.controls().len();
                (i < 2 && c.approval.answer(i)).then(|| (Self::decision(i).1.to_owned(), true))
            } else {
                None
            }
        });
        let Some((name, back)) = action else {
            return false;
        };
        if back {
            story.set(Control::Pending, Value::Flag(false));
            story.set_cursor(0);
        }
        story.held.note = Some(name);
        story.held.presses[0] = story.held.presses[0].saturating_add(1);
        true
    }
    fn result(&self, story: &WidgetStory) -> Option<String> {
        Some(
            story
                .held
                .note
                .clone()
                .unwrap_or_else(|| text(Key::SmallChatName).into()),
        )
    }
}

// ------------------------------------------------------------ icon button

/// `koru_ui::icon_button::draw_focused`: the entry point that takes every
/// input the icon button has. The older ones (`draw`, `draw_toned`,
/// `draw_with`, `draw_with_in`, `IconButton::draw`) call the same painter
/// with fewer of them.
pub(super) struct IconButtonStory;

impl IconButtonStory {
    /// `Tone`'s members, in the order the registration lists them.
    const TONES: [Tone; 3] = [Tone::Default, Tone::Danger, Tone::Quiet];
    /// `Metrics`' constants, in the order the registration lists them.
    const METRICS: [Metrics; 3] = [Metrics::STANDARD, Metrics::INLINE, Metrics::COMPACT];
    /// A page's or a row's own button: the slot an inline button is given.
    const INLINE: f32 = 28.0;

    fn metrics(story: &WidgetStory) -> Metrics {
        Self::METRICS[story.choice(Control::Size).min(Self::METRICS.len() - 1)]
    }
}

impl Widget for IconButtonStory {
    fn id(&self) -> &'static str {
        registry::ICON_BUTTON_STORY
    }

    /// The slot each metrics is made for: a caption button's, an inline
    /// square, or the compact control's own measured size.
    fn size(&self, story: &WidgetStory, _: &mut TextEngine, _: f32) -> (f32, f32) {
        match story.choice(Control::Size) {
            0 => (theme::CAPTION_BTN, theme::CAPTION_H),
            1 => (Self::INLINE, Self::INLINE),
            _ => (
                Metrics::COMPACT.control_width(),
                Metrics::COMPACT.control_height(),
            ),
        }
    }

    fn parts(&self, story: &WidgetStory, _: &mut TextEngine, rect: Rect) -> Vec<Part> {
        let button = Part::button("button", rect, text(Key::UiLabOptionPin))
            .disabled(story.flag(Control::Disabled));
        vec![if story.flag(Control::Selected) {
            button.role(PartRole::Pressed(true))
        } else {
            button
        }]
    }

    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        icon_button::draw_focused(
            canvas.scene,
            canvas.root,
            canvas.engine,
            rect,
            icons::PUSH_PIN,
            State {
                hovered: pointed.hovered.is_some(),
                active: story.flag(Control::Selected),
                disabled: story.flag(Control::Disabled),
            },
            Self::metrics(story),
            Self::TONES[story.choice(Control::Tone).min(Self::TONES.len() - 1)],
            pointed.focused.is_some(),
        );
    }

    fn press(&self, story: &mut WidgetStory, _: usize) -> bool {
        story.held.presses[0] = story.held.presses[0].saturating_add(1);
        true
    }

    fn result(&self, story: &WidgetStory) -> Option<String> {
        Some(presses_line(story.held.presses[0]))
    }
}

// ----------------------------------------------------------- button group

/// `koru_ui::button_group::ButtonGroup`: the cluster the window caption's
/// three controls are, laid out by `slots_right`, each an `IconButton`
/// with a typed click result.
pub(super) struct ButtonGroupStory;

impl ButtonGroupStory {
    /// Each button: its part, its glyph, what it is called and its tone.
    const BUTTONS: [(&'static str, char, Key, Tone); 3] = [
        (
            "minimize",
            icons::WINDOW_MINIMISE,
            Key::WindowMinimize,
            Tone::Default,
        ),
        (
            "maximize",
            icons::SQUARE,
            Key::WindowMaximize,
            Tone::Default,
        ),
        (
            "close",
            icons::WINDOW_CLOSE,
            Key::WindowCloseWindow,
            Tone::Danger,
        ),
    ];

    /// The group as a caller builds it: fully formed buttons, each with the
    /// slot `slots_right` gave it and its index as its action.
    fn group(story: &WidgetStory, rect: Rect, hovered: Option<usize>) -> ButtonGroup<usize> {
        let slots = button_group::slots_right(rect, theme::CAPTION_BTN, Self::BUTTONS.len());
        ButtonGroup::new(
            slots
                .into_iter()
                .zip(Self::BUTTONS)
                .enumerate()
                .map(|(at, (slot, (_, glyph, _, tone)))| {
                    IconButton::new(glyph, slot)
                        .on_click(at)
                        .tone(tone)
                        .with_state(State {
                            hovered: hovered == Some(at),
                            active: false,
                            disabled: story.flag(Control::Disabled),
                        })
                })
                .collect::<Vec<_>>(),
        )
    }
}

impl Widget for ButtonGroupStory {
    fn id(&self) -> &'static str {
        registry::BUTTON_GROUP_STORY
    }

    fn size(&self, _: &WidgetStory, _: &mut TextEngine, _: f32) -> (f32, f32) {
        (
            theme::CAPTION_BTN * Self::BUTTONS.len() as f32,
            theme::CAPTION_H,
        )
    }

    fn parts(&self, story: &WidgetStory, _: &mut TextEngine, rect: Rect) -> Vec<Part> {
        let group = Self::group(story, rect, None);
        group
            .buttons()
            .iter()
            .zip(Self::BUTTONS)
            .map(|(button, (part, _, name, _))| {
                // `IconButton::draw` takes no focus: the window rings the
                // button the keyboard is on.
                Part::button(part, button.rect(), text(name))
                    .disabled(story.flag(Control::Disabled))
                    .ringed()
            })
            .collect()
    }

    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        Self::group(story, rect, pointed.hovered).draw(canvas.scene, canvas.root, canvas.engine);
    }

    /// The press is answered by the group's own typed result for the
    /// button's slot, as a host answers a click.
    fn press(&self, story: &mut WidgetStory, part: usize) -> bool {
        let rect = Rect::new(
            0.0,
            0.0,
            theme::CAPTION_BTN * Self::BUTTONS.len() as f32,
            theme::CAPTION_H,
        );
        let group = Self::group(story, rect, None);
        let Some((x, y)) = group
            .buttons()
            .get(part)
            .map(|button| button.rect().centre())
        else {
            return false;
        };
        let Some(action) = group.action_at(x, y) else {
            return false;
        };
        story.held.chosen = Some(action);
        story.held.presses[0] = story.held.presses[0].saturating_add(1);
        true
    }

    fn result(&self, story: &WidgetStory) -> Option<String> {
        Some(match story.held.chosen {
            Some(at) => koru_i18n::fill(
                text(Key::UiLabResultLastPressed),
                &[text(Self::BUTTONS[at.min(Self::BUTTONS.len() - 1)].2)],
            ),
            None => presses_line(0),
        })
    }
}

// ----------------------------------------------------------- split button

/// `koru_ui::split_button::SplitButton`: an action and, beside it in the
/// same pill, an independently pressed menu target.
pub(super) struct SplitButtonStory;

impl SplitButtonStory {
    /// `SplitTone`'s members, in the order the registration lists them.
    const TONES: [SplitTone; 4] = [
        SplitTone::Accent,
        SplitTone::Success,
        SplitTone::Neutral,
        SplitTone::Warning,
    ];

    /// The button as a caller states it. The reveal of the menu's lane and
    /// the chevron's turn are animated by the caller; the story shows each
    /// at rest or at its end, without the motion between.
    fn button(story: &WidgetStory, rect: Rect, pointed: Pointed) -> SplitButton {
        let open = story.held.on;
        let shown = open || pointed.hovered.is_some() || pointed.focused.is_some();
        SplitButton {
            rect,
            tone: Self::TONES[story.choice(Control::Tone).min(Self::TONES.len() - 1)],
            action_enabled: !story.flag(Control::Disabled),
            action_hot: pointed.hovered == Some(0),
            action_focused: pointed.focused == Some(0),
            menu_hot: pointed.hovered == Some(1),
            menu_focused: pointed.focused == Some(1),
            menu_open: open,
            reveal: if shown { 1.0 } else { 0.0 },
            chevron_turn: if open { 1.0 } else { 0.0 },
        }
    }
}

impl Widget for SplitButtonStory {
    fn id(&self) -> &'static str {
        registry::SPLIT_BUTTON_STORY
    }

    fn size(&self, _: &WidgetStory, _: &mut TextEngine, _: f32) -> (f32, f32) {
        (SplitButton::W, SplitButton::H)
    }

    fn parts(&self, story: &WidgetStory, _: &mut TextEngine, rect: Rect) -> Vec<Part> {
        let button = Self::button(story, rect, Pointed::default());
        vec![
            // The menu keeps its own target while the action is off.
            Part::button("action", button.action_rect(), text(Key::UiLabPartAction))
                .disabled(story.flag(Control::Disabled)),
            Part::button("menu", button.menu_rect(), text(Key::UiLabMenuName))
                .role(PartRole::Pressed(story.held.on)),
        ]
    }

    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        Self::button(story, rect, pointed).draw(
            canvas.scene,
            canvas.root,
            canvas.engine,
            icons::ARROW_UP,
            icons::SPARKLE,
        );
    }

    /// The action is counted; the menu target opens and closes. The menu
    /// itself is the caller's and is not part of this component.
    fn press(&self, story: &mut WidgetStory, part: usize) -> bool {
        let at = part.min(1);
        story.held.presses[at] = story.held.presses[at].saturating_add(1);
        if at == 1 {
            story.held.on = !story.held.on;
        }
        true
    }

    fn result(&self, story: &WidgetStory) -> Option<String> {
        let lang = koru_i18n::current();
        let [action, menu] = story
            .held
            .presses
            .map(|count| koru_i18n::number::decimal(lang, count));
        Some(koru_i18n::fill(
            text(Key::UiLabResultSplit),
            &[&action, &menu],
        ))
    }
}

// ------------------------------------------------------------------- copy

/// `koru_ui::copy_affordance::CopyAffordance`: the copy icon that turns to
/// a check. See the module note for what a press does here.
pub(super) struct CopyStory;

impl CopyStory {
    /// The square the icon is given beside what it copies.
    const SLOT: f32 = 20.0;
}

impl Widget for CopyStory {
    fn id(&self) -> &'static str {
        registry::COPY_STORY
    }

    fn sample(&self, control: Control) -> Option<Key> {
        (control == Control::Text).then_some(Key::UiLabTextSample)
    }

    fn size(&self, _: &WidgetStory, _: &mut TextEngine, _: f32) -> (f32, f32) {
        (Self::SLOT, Self::SLOT)
    }

    fn parts(&self, _: &WidgetStory, _: &mut TextEngine, rect: Rect) -> Vec<Part> {
        // The affordance draws no keyboard-focus state.
        vec![Part::button("copy", rect, text(Key::MenuCopy)).ringed()]
    }

    fn paint(&self, story: &WidgetStory, canvas: &mut Canvas<'_>, rect: Rect, pointed: Pointed) {
        let mut affordance = CopyAffordance::default();
        if story.held.on {
            // The confirmation, as `click` shows it. In the app the check
            // holds for a moment and turns back on the host's clock; the
            // Lab runs no clock, so here it holds until Reset.
            affordance.confirm(Instant::now());
        }
        affordance.draw_icon(
            canvas.scene,
            canvas.root,
            canvas.engine,
            rect,
            pointed.hovered.is_some(),
        );
    }

    fn press(&self, story: &mut WidgetStory, _: usize) -> bool {
        // Never `CopyAffordance::click`: it writes the system clipboard.
        story.held.note = Some(story.text(Control::Text).to_owned());
        story.held.on = true;
        story.held.presses[0] = story.held.presses[0].saturating_add(1);
        true
    }

    fn result(&self, story: &WidgetStory) -> Option<String> {
        Some(match &story.held.note {
            Some(copied) => koru_i18n::fill(text(Key::UiLabResultCopied), &[copied]),
            None => text(Key::UiLabResultNotCopied).to_owned(),
        })
    }
}
