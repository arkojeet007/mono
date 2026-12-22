// SPDX-License-Identifier: MPL-2.0
//! The review card's chrome as measured trees: a header with the Bot's face,
//! the Routine's name and its line, *Needs you*, the result's place in the
//! queue between its arrows, and close; and a footer with the decisions at
//! its start and the result's tools and *Edit routine* at its end, wrapping
//! at narrow widths (Steven, 2026-11-29: "a much cleaner header and
//! footer", the canvas's *Structured brief*).
use super::*;
use koru_draw::el::{
    El, FrameCx, Interaction, Key, Length, Look, Ring, Role, StateRecipe, col, divider, icon, leaf,
    row, spacer, text,
};
use koru_draw::theme::{IconSize, Ink, Line, Metric, Radius, Surface, roles};
use koru_ui::button::ActionButton as Button;
use questions::elements::{self, ButtonSpec};

#[cfg(test)]
mod tests;

const HEADER: &str = "Routine review header";
const HEADER_BLOCK: &str = "Routine review heading";
const FOOTER: &str = "Routine review actions";
pub(super) const BODY: &str = "Routine review result";
/// The header's arrows and close: the reply action buttons' square.
const ICON_BUTTON: Metric = Metric::new("REVIEW_ICON_BUTTON", 28.0);
/// The Bot's face at the header's start.
const FACE: f32 = 32.0;
/// *Needs you*: its height, its sides, and its dot.
const PILL_H: f32 = 22.0;
const PILL_PAD: f32 = 8.0;
const PILL_DOT: f32 = 6.0;

/// The header buttons light under the pointer and ring under the keyboard.
static ICON_STATES: StateRecipe = StateRecipe {
    name: "review header button",
    base: Look::NONE,
    selected: Look::NONE,
    hover: Look::bg(Surface::Hover),
    pressed: Look::NONE,
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

/// One header button: which part, whether it acts now, and its name.
pub struct Arrow<'a> {
    pub part: Part,
    pub enabled: bool,
    pub name: &'a str,
}

pub struct Spec<'a> {
    pub id: Uuid,
    /// The Routine's name; what the card holds while it shows no result.
    pub title: &'a str,
    pub rtl: bool,
    /// The line under it: the Bot and when the result came.
    pub subtitle: Option<&'a str>,
    /// **When the Routine runs next**, at the line's end beside a clock
    /// (2026-12-03, the canvas's *Schedule Group*).
    pub next: Option<&'a str>,
    /// **The run's facts**, after the line, that open its details
    /// (2026-12-03): the run, whether they are open, and how far their
    /// chevron has turned.
    pub run: Option<RunFacts<'a>>,
    /// The Bot's face and name, at the header's start.
    pub face: Option<(u8, &'a str)>,
    /// *Needs you*, while the shown result waits on the person.
    pub needs_you: Option<&'a str>,
    /// Where the shown result is in the queue: *1 of 5*, between the arrows.
    pub position: Option<&'a str>,
    /// The position opens the queue's menu, under this name (2026-11-24).
    pub count_menu: Option<&'a str>,
    /// **Showing one Routine**: its name, the chip's close name, and the
    /// label that clears its cards.
    pub filter: Option<(&'a str, &'a str, &'a str)>,
    /// The header's buttons, in order: the arrows, *Full view* or its way
    /// back, and close.
    pub arrows: Vec<Arrow<'a>>,
    /// The footer's line of keys, between the decisions and the tools:
    /// the full view's (2026-11-25).
    pub hint: Option<&'a str>,
    /// The footer's own width when it is not the header's: the full view's
    /// reading column.
    pub footer_width: Option<f32>,
    /// The footer's icon buttons at its end: the reply actions a chat reply
    /// has (copy, save as document), in the same glyphs.
    pub tools: &'a [Arrow<'a>],
    /// The card's documents, each a row with *Open*: its part, its label
    /// and its quiet detail line.
    pub documents: &'a [(Part, String, Option<String>)],
    /// *Open*, in the person's language.
    pub open: &'a str,
    /// The footer's labelled actions, in focus order; `true` is primary.
    pub actions: &'a [(Part, String, bool)],
    /// Routine actions sit beside the title on a page and in the footer on a card.
    pub metrics: Option<&'a str>,
    pub edit: Option<(&'a str, &'a str)>,
    pub focused: Option<Part>,
    pub busy: bool,
    /// **The review as a page** (Steven, 2026-12-02, the canvas's *Full
    /// Page Card*): a bar with *Back to chat* and the pager, the Routine's
    /// heading with its action icons, and a footer of decisions
    /// in the reading column. `back` is *Back to chat*'s label.
    pub page: Option<&'a str>,
}

/// The header's run facts: see [`Spec::run`].
pub struct RunFacts<'a> {
    pub lang: koru_i18n::Lang,
    pub report: &'a koru_ai_core::bots::routines::RoutineRunReport,
    pub open: bool,
    pub turn: f32,
}

/// The page's heading: 22 px on 28, bold — the canvas's 22/1.3, at the
/// app's text size. Bold rather than the canvas's 600: SemiBold in the
/// app's face read thin (Steven, 2026-12-02, of a Bot's name).
fn page_title() -> theme::TextStyle {
    theme::TextStyle::new(
        theme::app_metrics(theme::TextMetrics::new(22.0, 28.0)),
        theme::FontWeight::Bold,
    )
}
const PAGE_TITLE: koru_draw::theme::tokens::TextRole =
    koru_draw::theme::tokens::TextRole::new("review_page_title", page_title);

/// *Back to chat*, at the page bar's start.
pub(super) const BACK: &str = "Routine review back";
/// The page bar: *Back to chat*, and the pager at its end.
pub(super) const PAGE_BAR: &str = "Routine review page bar";

pub(super) struct Chrome {
    header: El,
    footer: Option<El>,
    keys: Vec<(Part, Key, bool)>,
    focused: Option<Key>,
}

fn key(id: Uuid, part: Part) -> Key {
    Key::model(id.as_u128(), part.name())
}

fn icon_button(key: Key, part: Part, name: &str, enabled: bool) -> El {
    let glyph = match part {
        Part::Previous => icons::CARET_LEFT,
        Part::Next => icons::CARET_RIGHT,
        Part::Copy => icons::COPY,
        Part::Save => icons::FLOPPY_DISK,
        Part::EditDraft | Part::EditRoutine => icons::PENCIL,
        Part::RoutineMetrics => icons::CHART_BAR,
        Part::Expand => icons::CORNERS_OUT,
        Part::Collapse => icons::WINDOW_RESTORE,
        _ => icons::WINDOW_CLOSE,
    };
    row("Routine review header button")
        .w(ICON_BUTTON)
        .h(ICON_BUTTON)
        .items_center()
        .radius(Radius::M)
        .child(spacer())
        .child(icon(glyph, IconSize::S).decorative().ink(if enabled {
            Ink::Secondary
        } else {
            Ink::Hint
        }))
        .child(spacer())
        .states(&ICON_STATES)
        .id(key)
        .hit()
        .focusable()
        .disabled(!enabled)
        .semantics(Role::Button)
        .name_text(name)
}

impl Spec<'_> {
    /// Embed the Bot's review in a host element tree. Only enabled controls
    /// participate in the host's action map and keyboard traversal.
    pub fn elements(
        &self,
        engine: &mut TextEngine,
        width: f32,
        mut register: impl FnMut(Part, Key),
    ) -> (El, Option<El>) {
        let page = Chrome::new(engine, self, width);
        for (part, key, enabled) in page.keys {
            if enabled {
                register(part, key);
            }
        }
        (page.header, page.footer)
    }
}

impl Chrome {
    pub fn new(engine: &mut TextEngine, spec: &Spec, width: f32) -> Self {
        let mut keys = vec![];
        let inset = Space::S3.px(Profile::Desktop);
        let small = Space::S1.px(Profile::Desktop);
        let gap = Space::S2.px(Profile::Desktop);
        let available = (width - 2.0 * inset).max(1.0);

        // **The controls at the end**: *Needs you*, the arrows with the
        // position between them, the size button and close. Measured first:
        // the name and its line give way to them, and elide past that.
        let mut controls: Vec<El> = vec![];
        let mut controls_w = 0.0;
        let mut add = |controls: &mut Vec<El>, el: El, w: f32| {
            controls_w += w + if controls.is_empty() { 0.0 } else { small };
            controls.push(el);
        };
        if let Some(label) = spec.needs_you {
            let w = pill_width(engine, label);
            add(
                &mut controls,
                leaf(
                    "Routine review needs you",
                    Pill {
                        label: label.to_owned(),
                        width: w,
                    },
                )
                .semantic()
                .name_text(label)
                .w(Length::Runtime(w, "measured needs you"))
                .h(Length::Runtime(PILL_H, "needs you pill")),
                w,
            );
        }
        // The position, and the queue's menu where there is one to open.
        let caret_w = ICON_BUTTON.value * 0.5;
        let mut position = match (spec.position, spec.count_menu) {
            (None, None) => None,
            (words, menu) => {
                let words_w = words.map_or(0.0, |words| {
                    engine.simple_layout(words, crate::role::meta()).width()
                });
                let mut el = row("Routine review count")
                    .h(ICON_BUTTON)
                    .pad_x(Space::S1)
                    .gap(Space::S1)
                    .items_center()
                    .radius(Radius::M)
                    .children(words.map(|words| {
                        text(words)
                            .role(roles::META)
                            .ink(Ink::Secondary)
                            .w(Length::Runtime(words_w, "measured review position"))
                    }));
                let mut w = words_w + 2.0 * small;
                if let Some(name) = menu {
                    let key = key(spec.id, Part::Count);
                    keys.push((Part::Count, key, true));
                    w += caret_w + if words.is_some() { small } else { 0.0 };
                    el = el
                        .child(
                            icon(icons::CARET_DOWN, IconSize::S)
                                .decorative()
                                .ink(Ink::Secondary),
                        )
                        .states(&ICON_STATES)
                        .id(key)
                        .hit()
                        .focusable()
                        .semantics(Role::Button)
                        .name_text(name);
                }
                Some((el, w))
            }
        };
        for arrow in &spec.arrows {
            // The position sits after *Previous*, before whatever follows.
            if arrow.part != Part::Previous
                && let Some((el, w)) = position.take()
            {
                add(&mut controls, el, w);
            }
            // Close stays usable while a request is pending.
            let enabled = arrow.enabled && (!spec.busy || arrow.part == Part::Close);
            let key = key(spec.id, arrow.part);
            keys.push((arrow.part, key, enabled));
            add(
                &mut controls,
                icon_button(
                    key,
                    match (spec.rtl, arrow.part) {
                        (true, Part::Previous) => Part::Next,
                        (true, Part::Next) => Part::Previous,
                        _ => arrow.part,
                    },
                    arrow.name,
                    enabled,
                ),
                ICON_BUTTON.value,
            );
        }
        if let Some((el, w)) = position.take() {
            add(&mut controls, el, w);
        }
        if let Some(back) = spec.page {
            let header = page_header(engine, spec, width, back, controls, controls_w, &mut keys);
            let footer = footer(engine, spec, width, &mut keys);
            return Self {
                header,
                footer,
                keys,
                focused: spec.focused.map(|part| key(spec.id, part)),
            };
        }
        let face_w = if spec.face.is_some() { FACE + gap } else { 0.0 };
        let words_w = (available - face_w - controls_w - gap).max(0.0);
        let mut header = row(HEADER)
            .pad_x(Space::S3)
            .pad_top(Space::S3)
            .pad_bottom(Space::S2)
            .gap(Space::S2)
            .items_center();
        if let Some((face, name)) = spec.face {
            header = header.child(
                leaf(
                    "Routine review face",
                    FaceLeaf {
                        face,
                        name: name.to_owned(),
                    },
                )
                .decorative()
                .w(Length::Runtime(FACE, "review face"))
                .h(Length::Runtime(FACE, "review face")),
            );
        }
        // The Routine's name at 18 px, the type scale's `UI_TITLE` step
        // (Steven, 2026-11-30: "Increase the title font size").
        let mut heading = col("Routine review title").child(
            text(spec.title)
                .role(roles::PANE_TITLE)
                .ink(Ink::Primary)
                .emphasis(true)
                .truncate()
                .w(Length::Runtime(words_w, "bounded review title")),
        );
        if let Some(line) = spec.subtitle.filter(|line| !line.is_empty()) {
            heading = heading.child(
                text(line)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate()
                    .w(Length::Runtime(words_w, "bounded review line")),
            );
        }
        header = header.child(heading).child(spacer()).child(
            row("Routine review controls")
                .gap(Space::S1)
                .items_center()
                .children(controls),
        );
        let mut block = col(HEADER_BLOCK).child(header);
        if let Some(filter) = filter_row(engine, spec, available, Space::S3, &mut keys) {
            block = block.child(filter).child(divider(Line::Divider));
        }
        let header = col("Routine review header slot").child(block);

        let footer = footer(engine, spec, width, &mut keys);
        Self {
            header,
            footer,
            keys,
            focused: spec.focused.map(|part| key(spec.id, part)),
        }
    }

    pub fn header_height(&self, width: f32) -> f32 {
        measure(&self.header, HEADER_BLOCK, width)
    }
    pub fn footer_height(&self, width: f32) -> f32 {
        self.footer
            .as_ref()
            .map_or(0.0, |f| measure(f, FOOTER, width))
    }
    /// The part under `(x, y)` that acts now, given where each tree sits.
    pub fn hit(&self, header: Rect, footer: Option<Rect>, x: f32, y: f32) -> Option<Part> {
        let mut hit = elements::layout(&self.header, header, FrameCx::root()).hit_at(x, y);
        if hit.is_none()
            && let (Some(tree), Some(rect)) = (&self.footer, footer)
        {
            hit = elements::layout(tree, rect, FrameCx::root()).hit_at(x, y);
        }
        let hit = hit?;
        // A disabled control still reports its key; it does not act.
        self.keys
            .iter()
            .find(|(_, key, enabled)| *key == hit && *enabled)
            .map(|(part, _, _)| *part)
    }
    /// Every control where `header` and `footer` put it, and whether it
    /// acts now: what the pointer's hover and tooltips are read against.
    pub fn targets(&self, header: Rect, footer: Option<Rect>) -> Vec<(Part, Rect, bool)> {
        let header = elements::layout(&self.header, header, FrameCx::root());
        let footer = self
            .footer
            .as_ref()
            .zip(footer)
            .map(|(tree, rect)| elements::layout(tree, rect, FrameCx::root()));
        self.keys
            .iter()
            .filter_map(|(part, key, enabled)| {
                header
                    .node(*key)
                    .or_else(|| footer.as_ref()?.node(*key))
                    .map(|node| (*part, node.rect, *enabled))
            })
            .collect()
    }
    #[cfg(test)]
    pub fn rect_of(&self, part: Part, header: Rect, footer: Option<Rect>) -> Option<Rect> {
        let (_, key, _) = self.keys.iter().find(|(p, _, _)| *p == part)?;
        elements::layout(&self.header, header, FrameCx::root())
            .node(*key)
            .map(|node| node.rect)
            .or_else(|| {
                let tree = self.footer.as_ref()?;
                elements::layout(tree, footer?, FrameCx::root())
                    .node(*key)
                    .map(|node| node.rect)
            })
    }
    fn paint(
        &self,
        tree: &El,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: Rect,
        pointer: (f32, f32),
    ) {
        let hot = elements::layout(tree, rect, FrameCx::root()).hit_at(pointer.0, pointer.1);
        let frame = elements::layout(
            tree,
            rect,
            FrameCx::root().with_interaction(Interaction {
                hot,
                pressed: None,
                focused: self.focused,
            }),
        );
        frame.paint(tree, canvas, root, engine);
    }
    pub fn draw(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        header: Rect,
        footer: Option<Rect>,
        pointer: (f32, f32),
    ) {
        self.paint(&self.header, canvas, root, engine, header, pointer);
        if let (Some(tree), Some(rect)) = (&self.footer, footer) {
            self.paint(tree, canvas, root, engine, rect, pointer);
        }
    }
}

/// **Showing one Routine** (2026-11-24): a chip says which, its close
/// shows them all again, and its cards can be cleared.
fn filter_row(
    engine: &mut TextEngine,
    spec: &Spec,
    available: f32,
    inset: Space,
    keys: &mut Vec<(Part, Key, bool)>,
) -> Option<El> {
    let (name, every, clear) = spec.filter?;
    let every_key = key(spec.id, Part::ShowEvery);
    keys.push((Part::ShowEvery, every_key, true));
    let clear_key = key(spec.id, Part::ClearThese);
    keys.push((Part::ClearThese, clear_key, !spec.busy));
    let measured = ActionButton::new(clear, ActionStyle::Secondary, None)
        .width(engine)
        .min(available * 0.5);
    let chip = row("Routine review filter chip")
        .pad_x(Space::S2)
        .gap(Space::S1)
        .items_center()
        .radius(Radius::L)
        .bg(Surface::Hover)
        .child(
            text(name)
                .role(roles::META)
                .ink(Ink::Primary)
                .truncate()
                .w(Length::Runtime(
                    engine
                        .simple_layout(name, crate::role::meta())
                        .width()
                        .min((available - measured - ICON_BUTTON.value * 2.0).max(1.0)),
                    "bounded filter name",
                )),
        )
        .child(icon_button(every_key, Part::ShowEvery, every, true));
    Some(
        row("Routine review filter")
            .pad_x(inset)
            .pad_y(Space::S1)
            .gap(Space::S2)
            .items_center()
            .child(chip)
            .child(spacer())
            .child(
                elements::button(
                    "Routine review clear these",
                    &ButtonSpec {
                        key: clear_key,
                        label: clear.to_owned(),
                        width: measured,
                        primary: false,
                        ghost: false,
                        disabled: spec.busy,
                        focused: spec.focused == Some(Part::ClearThese),
                        mnemonic: None,
                        icon: None,
                    },
                )
                .w(Length::Runtime(measured, "measured clear these")),
            ),
    )
}

/// **The review as a page** (the canvas's *Full Page Card*, 2026-12-02).
/// Laid out `width` wide: the reading column and a small step either side,
/// so the controls' plates sit outside the column and their glyphs and
/// words on its edges, as the canvas draws them.
///
/// - The bar: *Back to chat* at the start, the pager at the end — 8 above
///   and under its 28 px controls, 44 in all.
/// - 32 down, the heading: the Bot's face, 12, then the Routine's name
///   and actions above the Bot, time, usage and next run.
/// - 32 more, where the result's words begin.
fn page_header(
    engine: &mut TextEngine,
    spec: &Spec,
    width: f32,
    back: &str,
    mut controls: Vec<El>,
    controls_w: f32,
    keys: &mut Vec<(Part, Key, bool)>,
) -> El {
    let edge = Space::S1.px(Profile::Desktop);
    let column = (width - 2.0 * edge).max(1.0);
    let back_key = key(spec.id, Part::Close);
    keys.push((Part::Close, back_key, true));
    let arrow_w = IconSize::S.px(Profile::Desktop);
    let label = engine.simple_layout(back, roles::ROW.style()).width();
    let label_space = 2.0 * edge + arrow_w + Space::S1_5.px(Profile::Desktop);
    let back_w = (label_space + label).min(column);
    let arrow = icon(
        if spec.rtl {
            icons::ARROW_RIGHT
        } else {
            icons::ARROW_LEFT
        },
        IconSize::S,
    )
    .decorative()
    .ink(Ink::Hint);
    let label = text(back)
        .role(roles::ROW)
        .ink(Ink::Secondary)
        .truncate()
        .w(Length::Runtime(
            (back_w - label_space).max(1.0),
            "bounded review back label",
        ));
    let back = row(BACK)
        .h(ICON_BUTTON)
        .pad_x(Space::S1)
        .gap(Space::S1_5)
        .items_center()
        .radius(Radius::M)
        .children(if spec.rtl {
            [label, arrow]
        } else {
            [arrow, label]
        })
        .states(&ICON_STATES)
        .id(back_key)
        .hit()
        .focusable()
        .semantics(Role::Button)
        .name_text(back);
    // Keep the pager intact in narrow panes. Split the bar before any
    // actionable target can collide with the translated Back label.
    let wrap = back_w + controls_w + Space::S4.px(Profile::Desktop) > width;
    let own_line = if controls_w > width && spec.needs_you.is_some() {
        Some(controls.remove(0))
    } else {
        None
    };
    if spec.rtl {
        controls.reverse();
    }
    let pager = row("Routine review pager")
        .items_center()
        .children(controls);
    let bar = if wrap {
        let start = row("Review back row").items_center().children(if spec.rtl {
            [spacer(), back]
        } else {
            [back, spacer()]
        });
        let end = row("Review pager row")
            .items_center()
            .children(if spec.rtl {
                [pager, spacer()]
            } else {
                [spacer(), pager]
            });
        col(PAGE_BAR)
            .pad_y(Space::S2)
            .gap(Space::S1)
            .child(start)
            .children(own_line)
            .child(end)
    } else {
        row(PAGE_BAR)
            .pad_y(Space::S2)
            .gap(Space::S2)
            .items_center()
            .children(if spec.rtl {
                [pager, spacer(), back]
            } else {
                [back, spacer(), pager]
            })
    };

    let face_w = if spec.face.is_some() {
        FACE + Space::S3.px(Profile::Desktop)
    } else {
        0.0
    };
    let words_w = (column - face_w).max(0.0);
    let mut heading = row(HEADER)
        .pad_x(Space::S1)
        .pad_top(if spec.needs_you.is_some() {
            Space::S5
        } else {
            Space::S8
        })
        .gap(Space::S3)
        .items_center();
    if let Some((face, name)) = spec.face {
        heading = heading.child(
            leaf(
                "Routine review face",
                FaceLeaf {
                    face,
                    name: name.to_owned(),
                },
            )
            .decorative()
            .w(Length::Runtime(FACE, "review face"))
            .h(Length::Runtime(FACE, "review face")),
        );
    }
    let mut actions = Vec::new();
    for (part, name) in [
        (Part::RoutineMetrics, spec.metrics),
        (Part::EditRoutine, spec.edit.map(|(_, name)| name)),
    ] {
        if let Some(name) = name {
            let id = key(spec.id, part);
            keys.push((part, id, true));
            actions.push(icon_button(id, part, name, true));
        }
    }
    // Reserve the controls first. A short title keeps both icons next to it.
    let gap = Space::S1_5.px(Profile::Desktop);
    let tools_w = actions.len() as f32 * ICON_BUTTON.value;
    let title_w = if actions.is_empty() {
        words_w
    } else {
        (words_w - tools_w - gap).max(1.)
    };
    let mut title = vec![
        text(spec.title)
            .named("Review routine name")
            .role(PAGE_TITLE)
            .ink(Ink::Primary)
            .truncate()
            .max_w(Length::Runtime(title_w, "bounded review title")),
    ];
    if !actions.is_empty() {
        if spec.rtl {
            actions.reverse();
        }
        title.push(
            row("Routine title actions")
                .items_center()
                .children(actions),
        );
    }
    if spec.rtl {
        title.reverse();
    }
    let mut words = col("Routine review title")
        .w(Length::Runtime(words_w, "review heading width"))
        .gap(Space::S0_5)
        .child(
            row("Routine name and actions")
                .gap(Space::S1_5)
                .items_center()
                .children(title),
        );

    if spec.rtl {
        words = words.items_end();
    }
    // Keep the schedule next to the run. On narrow pages wrap whole groups
    // so the usage button and its chevron always travel together.
    let mut details = Vec::new();
    let mut used = 0.;
    let detail_row = |mut items: Vec<El>| {
        if spec.rtl {
            items.reverse();
        }
        row("Routine review line").items_center().children(items)
    };
    if let Some(line) = spec.subtitle.filter(|line| !line.is_empty()) {
        used = engine
            .simple_layout(line, crate::role::meta())
            .width()
            .min(words_w);
        details.push(
            text(line)
                .role(roles::META)
                .ink(Ink::Hint)
                .truncate()
                .w(Length::Runtime(used, "bounded review line")),
        );
    }
    if let Some(next) = spec.next.filter(|next| !next.is_empty()) {
        let clock = icon(icons::CLOCK_COUNTDOWN, IconSize::XS)
            .decorative()
            .ink(Ink::Hint);
        let clock_w = IconSize::XS.px(Profile::Desktop) + gap;
        let next_w = engine
            .simple_layout(next, crate::role::meta())
            .width()
            .min((words_w - clock_w).max(1.));
        let label = text(next)
            .role(roles::META)
            .ink(Ink::Hint)
            .truncate()
            .w(Length::Runtime(next_w, "measured next run"));
        let schedule = row("Routine review schedule")
            .items_center()
            .gap(Space::S1_5)
            .children(if spec.rtl {
                [label, clock]
            } else {
                [clock, label]
            });
        if !details.is_empty() && used + Space::S3.px(Profile::Desktop) + clock_w + next_w > words_w
        {
            words = words.child(detail_row(std::mem::take(&mut details)));
            used = 0.;
        }
        used += clock_w
            + next_w
            + if details.is_empty() {
                0.
            } else {
                Space::S3.px(Profile::Desktop)
            };
        details.push(if details.is_empty() {
            schedule
        } else if spec.rtl {
            schedule.pad_end(Space::S3)
        } else {
            schedule.pad_start(Space::S3)
        });
    }
    if let Some((toggle, width)) = spec.run.as_ref().and_then(|run| {
        super::run_details::toggle(
            engine, spec.id, run.lang, run.report, run.open, run.turn, keys,
        )
    }) {
        if !details.is_empty() {
            let dot = "·";
            let separator = engine.simple_layout(dot, crate::role::meta()).width()
                + gap
                + Space::S0_5.px(Profile::Desktop);
            if used + separator + width > words_w {
                words = words.child(detail_row(std::mem::take(&mut details)));
            } else {
                details.push(
                    text(dot)
                        .role(roles::META)
                        .ink(Ink::Hint)
                        .pad_start(Space::S1_5)
                        .pad_end(Space::S0_5),
                );
            }
        }
        details.push(toggle);
    }
    if !details.is_empty() {
        words = words.child(detail_row(details));
    }
    heading = heading.child(words);

    let mut block = col(HEADER_BLOCK)
        .pad_bottom(if spec.needs_you.is_some() {
            Space::S5
        } else {
            Space::S8
        })
        .child(bar);
    if let Some(filter) = filter_row(engine, spec, column, Space::S1, keys) {
        block = block.child(filter);
    }
    col("Routine review header slot").child(block.child(heading))
}

/// The decisions, the result's tools and *Edit routine*, and the card's
/// documents: the card's footer strip, or the page's footer in its
/// reading column.
fn footer(
    engine: &mut TextEngine,
    spec: &Spec,
    width: f32,
    keys: &mut Vec<(Part, Key, bool)>,
) -> Option<El> {
    let inset = Space::S3.px(Profile::Desktop);
    let small = Space::S1.px(Profile::Desktop);
    let gap = Space::S2.px(Profile::Desktop);
    let available = (width - 2.0 * inset).max(1.0);
    // The full view's footer is its reading column's width.
    let card = spec.footer_width.is_none();
    // The page's footer is its reading column, edge to edge: its decisions
    // start where the result's words do (the canvas's *Full Page Card*).
    let page = spec.page.is_some();
    let available = spec.footer_width.map_or(available, |w| {
        if page {
            w.max(1.0)
        } else {
            (w - 2.0 * inset).max(1.0)
        }
    });
    // **The decisions lead**: the Bot's answers or *Done*, *Run
    // again*, *Skip*; the quiet ones without a frame.
    let mut start = vec![];
    // Each of `start`'s widths, in step with it: what a narrow footer
    // wraps them by.
    let mut start_widths: Vec<f32> = vec![];
    let mut start_w = 0.0;
    for (part, label, primary) in spec.actions {
        let remember = *part == Part::RememberClear;
        let primary_style = *primary && !remember;
        let ghost = remember || (!*primary && matches!(part, Part::Skip | Part::More));
        let style = if primary_style {
            ActionStyle::Primary
        } else if ghost {
            ActionStyle::Ghost
        } else {
            ActionStyle::Secondary
        };
        // *Done* wears the Enter key that answers it from an empty
        // composer (Steven, 2026-11-25).
        let glyph = if remember {
            Some(if *primary {
                icons::CHECK_SQUARE
            } else {
                icons::SQUARE
            })
        } else {
            (*part == Part::Ok).then_some(icons::KEY_RETURN)
        };
        let measured = ActionButton::new(label, style, glyph)
            .width(engine)
            .min(available);
        let key = key(spec.id, *part);
        keys.push((*part, key, !spec.busy));
        start.push(
            elements::button(
                "Routine review action",
                &ButtonSpec {
                    key,
                    label: label.clone(),
                    width: measured,
                    primary: primary_style,
                    ghost,
                    disabled: spec.busy,
                    focused: spec.focused == Some(*part),
                    // *Skip* teaches its Alt+S where the label has the letter.
                    mnemonic: (*part == Part::Skip)
                        .then(|| {
                            match koru_keys::registry::get(koru_keys::ShortcutId::ReviewSkip)
                                .chord
                                .on
                            {
                                koru_keys::On::Letter(letter) => Some(letter),
                                koru_keys::On::Named(_) => None,
                            }
                        })
                        .flatten(),
                    icon: glyph,
                },
            )
            .w(Length::Runtime(measured, "measured review action")),
        );
        start_w += measured + if start_widths.is_empty() { 0.0 } else { gap };
        start_widths.push(measured);
    }
    // **The result's tools keep the end**: copy, save, the draft's
    // edit, and *Edit routine*.
    let mut end = vec![];
    let mut end_w = 0.0;
    for tool in spec.tools {
        let enabled = tool.enabled && !spec.busy;
        let key = key(spec.id, tool.part);
        keys.push((tool.part, key, enabled));
        end_w += Button::H + if end.is_empty() { 0.0 } else { gap };
        end.push(elements::icon_button(
            "Routine review tool",
            &ButtonSpec {
                key,
                label: tool.name.to_owned(),
                width: Button::H,
                primary: false,
                ghost: true,
                disabled: !enabled,
                focused: spec.focused == Some(tool.part),
                mnemonic: None,
                icon: None,
            },
            match tool.part {
                Part::Copy => icons::COPY,
                Part::Save => icons::FLOPPY_DISK,
                _ => icons::PENCIL,
            },
        ));
    }
    // Page actions are already beside the title.
    for (part, label, name) in spec
        .metrics
        .map(|label| (Part::RoutineMetrics, label, label))
        .into_iter()
        .chain(
            spec.edit
                .map(|(label, name)| (Part::EditRoutine, label, name)),
        )
        .filter(|_| !page)
    {
        let key = key(spec.id, part);
        keys.push((part, key, true));
        let words_w = engine.simple_layout(label, crate::role::meta()).width();
        end_w += words_w + 2.0 * small + if end.is_empty() { 0.0 } else { gap };
        end.push(
            row(EDIT)
                .h(Length::Runtime(Button::H, "review edit routine"))
                .pad_x(Space::S1)
                .items_center()
                .radius(Radius::S)
                .child(
                    leaf(
                        "Routine review edit words",
                        LinkWords {
                            label: label.to_owned(),
                        },
                    )
                    .decorative()
                    .w(Length::Runtime(words_w, "measured edit routine")),
                )
                .states(&LINK_STATES)
                .id(key)
                .hit()
                .focusable()
                .semantics(Role::Button)
                .name_text(name),
        );
    }
    // **The card's documents** (2026-11-24): one row each, its label
    // and detail, and *Open*, above the answers.
    let mut documents = col("Routine review documents").gap(Space::S1);
    for (part, label, detail) in spec.documents {
        let key = key(spec.id, *part);
        keys.push((*part, key, !spec.busy));
        let mut words = col("Routine review document words")
            .child(text(label).role(roles::ROW).ink(Ink::Primary).truncate());
        if let Some(detail) = detail {
            words = words.child(
                text(detail)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            );
        }
        documents = documents.child(
            row("Routine review document")
                .pad(Space::S2)
                .gap(Space::S2)
                .items_center()
                .radius(Radius::M)
                .bg(Surface::Hover)
                .child(
                    icon(icons::FILE_DOC, IconSize::S)
                        .decorative()
                        .ink(Ink::Secondary),
                )
                .child(words)
                .child(spacer())
                .child(
                    text(spec.open)
                        .id(key)
                        .role(roles::ROW)
                        .ink(Ink::Accent)
                        .pad_x(Space::S1)
                        .radius(Radius::S)
                        .hit()
                        .focusable()
                        .action(koru_draw::el::Action::Click)
                        .semantics(Role::Button)
                        .name_text(&format!("{} {label}", spec.open))
                        .states(&ICON_STATES),
                ),
        );
    }
    let has_documents = !spec.documents.is_empty();
    (!start.is_empty() || !end.is_empty() || has_documents).then(|| {
        let line = |name, mut children: Vec<El>, lead: bool| {
            let mut line = row(name).gap(Space::S2).items_center();
            if spec.rtl {
                children.reverse();
            }
            if lead != spec.rtl {
                line = line.child(spacer());
            }
            line.children(children)
        };
        // The divider occupies the first pixel of the space above the actions.
        let mut body = col("Routine review footer body").gap(Space::S2);
        body = if page {
            body.pad_top(Space::Px(
                Space::S4.px(Profile::Desktop) - koru_draw::theme::BORDER_W as f32,
            ))
        } else {
            body.pad(Space::S3)
        };
        if has_documents {
            body = body.child(documents);
        }
        let between = if start.is_empty() || end.is_empty() {
            0.0
        } else {
            gap
        };
        if start_w + between + end_w <= available {
            // The full view's keys sit between, where they fit.
            let hint = spec.hint.and_then(|hint| {
                let w = engine.simple_layout(hint, crate::role::meta()).width();
                (start_w + gap + w + gap + end_w <= available).then(|| {
                    text(hint)
                        .named(HINT)
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .w(Length::Runtime(w, "measured review keys"))
                })
            });
            let mut buttons = start;
            buttons.extend(hint);
            buttons.push(spacer());
            buttons.extend(end);
            if spec.rtl {
                buttons.reverse();
            }
            body = body.child(
                row("Routine review answers")
                    .gap(Space::S2)
                    .items_center()
                    .children(buttons),
            );
        } else {
            // **The decisions wrap** rather than squeezing their
            // buttons: a long answer was cut to "…" (Steven,
            // 2026-11-25: "Show me the text"). Each button keeps its
            // measured width — a label wider than the whole footer is
            // the only one that elides. The tools take a line of their
            // own, at its end.
            let mut lines: Vec<Vec<El>> = vec![];
            let mut used = 0.0;
            for (button, w) in start.into_iter().zip(start_widths) {
                let fits = lines.last().is_some_and(|_| used + gap + w <= available);
                if fits {
                    used += gap + w;
                    lines.last_mut().unwrap().push(button);
                } else {
                    used = w;
                    lines.push(vec![button]);
                }
            }
            for children in lines {
                body = body.child(line("Routine review decisions", children, false));
            }
            if !end.is_empty() {
                body = body.child(line("Routine review tools", end, true));
            }
        }
        // Both hosts lay out this footer at the reading column's width.
        let mut footer = col(FOOTER).child(divider(Line::Divider).named("Routine review divider"));
        if card {
            footer = footer.bg(Surface::Ground).radius_bottom(Radius::L);
        }
        col("Routine review footer slot").child(footer.child(body))
    })
}

/// The full view's line of keys in the footer.
pub(super) const HINT: &str = "Routine review keys";

/// **The full view's arrows** (2026-11-25): a round button at each side of
/// the result, halfway down, on the raised plate — the header's arrows,
/// moved to where the eye reads from.
pub(super) const SIDE: f32 = 40.0;

pub(super) fn side_button(id: Uuid, part: Part, name: &str, enabled: bool) -> El {
    let glyph = if part == Part::Previous {
        icons::CARET_LEFT
    } else {
        icons::CARET_RIGHT
    };
    row("Routine review side arrow")
        .w(Length::Runtime(SIDE, "review side arrow"))
        .h(Length::Runtime(SIDE, "review side arrow"))
        .items_center()
        .radius(Radius::Full)
        .child(spacer())
        .child(icon(glyph, IconSize::M).decorative().ink(if enabled {
            Ink::Primary
        } else {
            Ink::Hint
        }))
        .child(spacer())
        .states(&ICON_STATES)
        .id(key(id, part))
        .hit()
        .focusable()
        .disabled(!enabled)
        .semantics(Role::Button)
        .name_text(name)
}

/// Paint a side arrow in `at`, lit under the pointer, ringed under the
/// keyboard.
pub(super) fn paint_side(
    tree: &El,
    canvas: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    at: Rect,
    pointer: (f32, f32),
    focused: Option<Key>,
) {
    let hot = elements::layout(tree, at, FrameCx::root()).hit_at(pointer.0, pointer.1);
    elements::layout(
        tree,
        at,
        FrameCx::root().with_interaction(Interaction {
            hot,
            pressed: None,
            focused,
        }),
    )
    .paint(tree, canvas, root, engine);
}

pub(super) fn side_key(id: Uuid, part: Part) -> Key {
    key(id, part)
}

/// The height of the part named `name` inside a slot laid out `width` wide.
pub(super) fn measure(tree: &El, name: &str, width: f32) -> f32 {
    elements::layout(
        tree,
        Rect::new(0.0, 0.0, width, f32::from(u16::MAX)),
        FrameCx::root(),
    )
    .rect_of(name)
    .map_or(0.0, |rect| rect.h)
}

/// The result's words: the reply's own Markdown blocks, laid out, so a drag
/// or a double click selects in them as in a chat reply.
pub(super) const WORDS: &str = "Routine review words";

struct Words {
    blocks: std::rc::Rc<Vec<super::card::CardBlock>>,
    height: f32,
    /// In bytes of the blocks' joined text.
    selected: Option<std::ops::Range<usize>>,
    pointer: std::rc::Rc<std::cell::Cell<Option<(f32, f32)>>>,
    link_previews: bool,
    icons: std::rc::Rc<HashMap<String, crate::IconSlot>>,
}

impl koru_draw::el::Leaf for Words {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        (width.unwrap_or(0.0), self.height)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        _: &mut TextEngine,
        at: Rect,
        _: &FrameCx,
        _: koru_draw::el::ElState,
    ) {
        use parley::editing::{Cursor, Selection};
        use parley::layout::Affinity;
        let pointer = self.pointer.get();
        for card in self.blocks.iter() {
            let (block, y) = (&card.block, at.y + card.top);
            if let Some(table) = &block.table {
                koru_markdown::table::draw_grid_styled(
                    canvas,
                    root,
                    table,
                    at.x,
                    y,
                    0.0,
                    None,
                    koru_markdown::table::TableStyle::HorizontalRules,
                );
                crate::draw_block_link_hover_underline(canvas, root, block, at.x, y, pointer);
                continue;
            }
            if block.rule {
                crate::draw_chat_rule(canvas, root, at.x, y, block.wrap_width, block.height());
                continue;
            }
            if block.code {
                crate::draw_code_panel(canvas, root, at.x, y, block.wrap_width, block.height());
            }
            let (dx, dy) = block.text_offset();
            let len = block.text.len();
            if let Some(range) = self.selected.clone()
                && block.image.is_none()
                && range.start < card.start + len
                && range.end > card.start
            {
                let from = range.start.saturating_sub(card.start).min(len);
                let to = (range.end - card.start).min(len);
                Selection::new(
                    Cursor::from_byte_index(&block.layout, from, Affinity::Downstream),
                    Cursor::from_byte_index(&block.layout, to, Affinity::Upstream),
                )
                .geometry_with(&block.layout, |bb, _| {
                    scene::fill(
                        canvas,
                        root,
                        theme::selection_color(),
                        &scene::rect(
                            at.x + dx + bb.x0 as f32,
                            y + dy + bb.y0 as f32,
                            (bb.x1 - bb.x0) as f32,
                            (bb.y1 - bb.y0) as f32,
                        ),
                    );
                });
            }
            // A picture's alt text stands in for it, dimmed, as it does
            // while a reply's picture loads.
            let ink = if block.code {
                None
            } else if block.image.is_some() || block.quote {
                Some(theme::p().text_dim)
            } else {
                Some(theme::p().text)
            };
            scene::draw_layout(canvas, root, &block.layout, at.x + dx, y + dy, ink);
            if !block.code {
                crate::draw_block_link_hover_underline(
                    canvas,
                    root,
                    block,
                    at.x + dx,
                    y + dy,
                    pointer,
                );
                if self.link_previews {
                    crate::draw_link_icons_with(canvas, root, block, at.x + dx, y + dy, |url| {
                        self.icons
                            .get(url)
                            .cloned()
                            .unwrap_or(crate::IconSlot::Hidden)
                    });
                }
            }
        }
    }
}

/// *Edit routine*, at the footer's end.
pub(super) const EDIT: &str = "Routine review edit";

/// *Edit routine* reads as a link: the plate under the pointer, the ring
/// under the keyboard.
pub(super) static LINK_STATES: StateRecipe = StateRecipe {
    name: "review edit link",
    base: Look::NONE,
    selected: Look::NONE,
    hover: Look::bg(Surface::Hover),
    pressed: Look::NONE,
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

/// *Edit routine*'s words: the secondary ink, underlined.
struct LinkWords {
    label: String,
}

impl koru_draw::el::Leaf for LinkWords {
    fn measure(&self, width: Option<f32>) -> (f32, f32) {
        let line = crate::role::meta().metrics.line_height;
        (width.unwrap_or(0.0), line)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let p = theme::p();
        let layout = engine.simple_layout(&self.label, crate::role::meta());
        let y = koru_ui::text_field::baseline_centred_y(&layout, at.y, at.h);
        scene::draw_layout(canvas, root, &layout, at.x, y, Some(p.text_dim));
        let baseline = layout
            .lines()
            .next()
            .map_or(at.h, |line| line.metrics().baseline);
        scene::fill(
            canvas,
            root,
            p.text_dim,
            &scene::rect(at.x, y + baseline + 2.0, layout.width(), 1.0),
        );
    }
}

/// The Bot's face, as its roster row and its tab draw it.
struct FaceLeaf {
    face: u8,
    name: String,
}

impl koru_draw::el::Leaf for FaceLeaf {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (FACE, FACE)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &FrameCx,
        _: koru_draw::el::ElState,
    ) {
        koru_draw::face::Face::new(self.face, &self.name).draw(canvas, root, engine, at);
    }
}

/// *Needs you*'s width: its sides, its dot and its words.
fn pill_width(engine: &mut TextEngine, label: &str) -> f32 {
    let words = engine.simple_layout(label, crate::role::meta()).width();
    2.0 * PILL_PAD + PILL_DOT + Space::S1.px(Profile::Desktop) + words
}

/// **Needs you**: a round pill in the notice colours, a dot and the words
/// (the canvas's *Structured brief*, 2026-11-29).
struct Pill {
    label: String,
    width: f32,
}

impl koru_draw::el::Leaf for Pill {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        (self.width, PILL_H)
    }
    fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        at: Rect,
        _: &FrameCx,
        _: koru_draw::el::ElState,
    ) {
        let p = theme::p();
        scene::fill(
            canvas,
            root,
            p.notice_bg,
            &scene::rrect(at.x, at.y, at.w, at.h, at.h * 0.5),
        );
        let dot_x = at.x + PILL_PAD;
        scene::fill(
            canvas,
            root,
            p.notice_fg,
            &vello::kurbo::Circle::new(
                (
                    f64::from(dot_x + PILL_DOT * 0.5),
                    f64::from(at.y + at.h * 0.5),
                ),
                f64::from(PILL_DOT * 0.5),
            ),
        );
        let layout = engine.simple_layout(&self.label, crate::role::meta());
        let x = dot_x + PILL_DOT + Space::S1.px(Profile::Desktop);
        let y = koru_ui::text_field::baseline_centred_y(&layout, at.y, at.h);
        scene::draw_layout(canvas, root, &layout, x, y, Some(p.notice_fg));
    }
}

/// The result's words, under the header.
#[allow(clippy::too_many_arguments)]
pub(super) fn body(
    blocks: std::rc::Rc<Vec<super::card::CardBlock>>,
    height: f32,
    selected: Option<std::ops::Range<usize>>,
    pointer: std::rc::Rc<std::cell::Cell<Option<(f32, f32)>>>,
    link_previews: bool,
    icons: std::rc::Rc<HashMap<String, crate::IconSlot>>,
    inset: bool,
    details: Option<El>,
) -> El {
    // The card's words sit in from its edges; the page's run its column.
    let inset = if inset { Space::S3 } else { Space::S0 };
    col("Routine review result slot").child(
        col(BODY)
            .pad_x(inset)
            .pad_bottom(Space::S3)
            // **The run's details open above the result** and push it down
            // (2026-12-03), 24 over its words.
            .children(details.map(|details| {
                col("Routine run details slot")
                    .pad_bottom(Space::S6)
                    .child(details)
            }))
            .child(
                koru_draw::el::leaf(
                    WORDS,
                    Words {
                        blocks,
                        height,
                        selected,
                        pointer,
                        link_previews,
                        icons,
                    },
                )
                .semantic()
                .h(Length::Runtime(height, "laid-out result words")),
            ),
    )
}

/// **The queue's menu** (2026-11-24): which cards to show — every
/// Routine's, or one Routine's — each with how many wait, then *Clear all*.
pub(super) struct MenuSpec<'a> {
    pub id: Uuid,
    pub show_heading: bool,
    pub heading: &'a str,
    /// Each choice: its part, its label, how many, and whether it is the
    /// one shown now.
    pub rows: Vec<(Part, String, String, bool)>,
    pub clear: Option<(Part, String)>,
    pub focused: Option<Part>,
}

const MENU: &str = "Routine review menu";
/// The menu's narrowest: it widens to its longest Routine name.
pub(super) const MENU_W: f32 = 248.0;
const MENU_PAD: Space = Space::S1_5;
const ROW_PAD: Space = Space::S2;
const ROW_GAP: Space = Space::S1_5;
const CHECK_SIZE: f32 = IconSize::S.px(Profile::Desktop);
/// And its widest (2026-11-26: "Design doesn't look good"): past this a
/// name ends in an ellipsis, its count still beside it.
pub(super) const MENU_MAX_W: f32 = 440.0;

pub(super) struct Menu {
    tree: El,
    keys: Vec<(Part, Key)>,
    focused: Option<Key>,
    /// Each row's words, for the width the menu asks for.
    words: Vec<(String, String)>,
}

impl Menu {
    pub fn new(spec: &MenuSpec) -> Self {
        let mut keys = vec![];
        let item = |key: Key, children: Vec<El>, name: &str| {
            row("Routine review menu item")
                .h(Metric::new("REVIEW_MENU_ITEM", 30.0))
                .pad_x(ROW_PAD)
                .gap(ROW_GAP)
                .items_center()
                .radius(Radius::M)
                .children(children)
                .states(&ICON_STATES)
                .id(key)
                .hit()
                .focusable()
                .semantics(Role::MenuItem)
                .name_text(name)
        };
        let tick = |checked: bool| {
            if checked {
                icon(icons::CHECK, IconSize::S)
                    .decorative()
                    .ink(Ink::Accent)
            } else {
                row("Routine review menu tick")
                    .w(Metric::new("REVIEW_MENU_TICK", CHECK_SIZE))
                    .h(Metric::new("REVIEW_MENU_TICK", CHECK_SIZE))
            }
        };
        let mut menu = col(MENU)
            .pad(MENU_PAD)
            .semantics(Role::Menu)
            .name_text(spec.heading);
        if spec.show_heading {
            menu = menu.child(
                text(spec.heading)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .emphasis(true)
                    .pad_x(Space::S2)
                    .pad_y(Space::S1),
            );
        }
        for (part, label, count, checked) in &spec.rows {
            let key = key(spec.id, *part);
            keys.push((*part, key));
            menu = menu.child(item(
                key,
                // The name gives way to its count, never the other way
                // round: it fills what is left and ends in an ellipsis.
                vec![
                    tick(*checked),
                    text(label)
                        .role(roles::ROW)
                        .ink(Ink::Primary)
                        .fill()
                        .truncate(),
                    text(count).role(roles::META).ink(Ink::Secondary),
                ],
                &format!("{label}, {count}"),
            ));
        }
        if let Some((part, label)) = &spec.clear {
            let key = key(spec.id, *part);
            keys.push((*part, key));
            let rule = col("Clear results separator")
                .pad_x(ROW_PAD)
                .pad_y(Space::S0_5)
                .child(divider(Line::Divider));
            menu = menu.child(rule).child(item(
                key,
                vec![
                    tick(false),
                    text(label).role(roles::ROW).ink(Ink::Primary).truncate(),
                ],
                label,
            ));
        }
        let mut words: Vec<(String, String)> = spec
            .rows
            .iter()
            .map(|(_, label, count, _)| (label.clone(), count.clone()))
            .collect();
        if let Some((_, label)) = &spec.clear {
            words.push((label.clone(), String::new()));
        }
        Self {
            tree: col("Routine review menu slot").child(menu),
            keys,
            focused: spec.focused.map(|part| key(spec.id, part)),
            words,
        }
    }
    /// **As wide as its longest row**, between [`MENU_W`] and
    /// [`MENU_MAX_W`], and never wider than `room`.
    pub fn width(&self, engine: &mut TextEngine, room: f32) -> f32 {
        let px = |space: Space| space.px(Profile::Desktop);
        // The tick, the gaps on either side of the name, the row's and the
        // menu's padding.
        let chrome = CHECK_SIZE + 2.0 * (px(ROW_GAP) + px(ROW_PAD) + px(MENU_PAD));
        let widest = self
            .words
            .iter()
            .map(|(label, count)| {
                engine.simple_layout(label, roles::ROW.style()).width()
                    + engine.simple_layout(count, roles::META.style()).width()
            })
            .fold(0.0, f32::max);
        (widest + chrome).ceil().clamp(MENU_W, MENU_MAX_W).min(room)
    }
    pub fn height(&self, width: f32) -> f32 {
        measure(&self.tree, MENU, width)
    }
    pub fn hit(&self, rect: Rect, x: f32, y: f32) -> Option<Part> {
        let hit = elements::layout(&self.tree, rect, FrameCx::root()).hit_at(x, y)?;
        self.keys
            .iter()
            .find(|(_, key)| *key == hit)
            .map(|(part, _)| *part)
    }
    pub fn targets(&self, rect: Rect) -> Vec<(Part, Rect, bool)> {
        let frame = elements::layout(&self.tree, rect, FrameCx::root());
        self.keys
            .iter()
            .filter_map(|(part, key)| frame.node(*key).map(|node| (*part, node.rect, true)))
            .collect()
    }
    pub fn draw(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: Rect,
        pointer: (f32, f32),
    ) {
        let _panel = scene::floating_panel_scope(
            canvas,
            root,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            &scene::Panel::popover(Space::S2.px(Profile::Desktop)),
        );
        let hot = elements::layout(&self.tree, rect, FrameCx::root()).hit_at(pointer.0, pointer.1);
        elements::layout(
            &self.tree,
            rect,
            FrameCx::root().with_interaction(Interaction {
                hot,
                pressed: None,
                focused: self.focused,
            }),
        )
        .paint(&self.tree, canvas, root, engine);
    }
}
