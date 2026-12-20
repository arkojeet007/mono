// SPDX-License-Identifier: MPL-2.0

//! **The Launcher as elements** (`koru_draw::el`): one tree, laid out once,
//! gives the drawing, the pointer, the scroll and the accessibility tree their
//! rectangles.
//!
//! ```text
//! col  Launcher
//!   row  Search bar              icon · the query field · the sort button
//!   Divider
//!   leaf Warning                 only while a service does not answer
//!   scroll  Launcher body        fill, the shared scrollbar
//!     col  Launcher list         a heading and its rows, section by section
//!       text Section heading
//!       row  Launcher row        mark · title · excerpt · where it is
//!   row  Reading offer           the line about pictures and scans
//!   row  Launcher footer         where the search is looking · what keys do
//! ```
//!
//! In a new tab the same parts stand in a column in the middle of the page,
//! the search bar has an edge of its own, and the footer is there only while
//! something is searched for.
//!
//! A [`Spec`] is everything the surface shows, already in words. Nothing here
//! reads the surface, so a state can be built and checked by itself.
//!
//! **A row out of sight keeps its box, its key and its name** and has nothing
//! in it: the list scrolls, reveals and is read out whole, and only the rows on
//! screen are set in type.

pub(crate) mod leaves;
mod tokens;

use koru_draw::el::{
    Action, El, Key, Length, Look, Role, StateRecipe, boxed, col, divider, icon, leaf, row,
    scroll_y, text,
};
use koru_draw::icons;
use koru_draw::theme::{IconSize, Ink, Line, Radius, Space, Surface, roles};
use koru_i18n::Key as Word;
use koru_ui::el_leaves::{KeyChipLeaf, WorkspaceTileLeaf};

use leaves::{ButtonLeaf, ExcerptLeaf, LineLeaf, MarkLeaf, OfferWords, WarningLeaf};
pub(crate) use leaves::{Excerpt, Lead, Mark, Words};
use tokens::{
    BOX_HEIGHT, CONTROL_SIZE, DUE_HEIGHT, FOOTER_CONTROL, LINK_HEIGHT, PIN_HEIGHT, START_HEIGHT,
    TALL_TILE_HEIGHT, TILE_HEIGHT, TILE_SIDE,
};
pub(crate) use tokens::{
    FOOTER_HEIGHT, HEADER_HEIGHT, NOT_SENT_HEIGHT, OFFER_HEIGHT, WARNING_HEIGHT,
};

/// The surface, as its keys name it.
pub(crate) const SURFACE: &str = "launcher";
pub(crate) const ROOT_KEY: Key = Key::surface(SURFACE, "root");
pub(crate) const QUERY_KEY: Key = Key::surface(SURFACE, "query");
/// The search box of a tab: what the accent edge is drawn round.
pub(crate) const BOX_KEY: Key = Key::surface(SURFACE, "box");
pub(crate) const SORT_KEY: Key = Key::surface(SURFACE, "sort");
pub(crate) const WARNING_KEY: Key = Key::surface(SURFACE, "warning");
pub(crate) const BODY_KEY: Key = Key::surface(SURFACE, "body");
pub(crate) const MESSAGE_KEY: Key = Key::surface(SURFACE, "message");
pub(crate) const OFFER_KEY: Key = Key::surface(SURFACE, "offer");
pub(crate) const SCOPE_KEY: Key = Key::surface(SURFACE, "scope");
pub(crate) const DESTINATION_KEY: Key = Key::surface(SURFACE, "destination");
pub(crate) const RESET_KEY: Key = Key::surface(SURFACE, "reset");
pub(crate) const WIDEN_KEY: Key = Key::surface(SURFACE, "widen");
pub(crate) const PROGRESS_KEY: Key = Key::surface(SURFACE, "progress");
pub(crate) const STOP_KEY: Key = Key::surface(SURFACE, "stop");
pub(crate) const CHIP_KEY: Key = Key::surface(SURFACE, "pasted-chip");
pub(crate) const REMOVE_KEY: Key = Key::surface(SURFACE, "pasted-remove");

/// The developer names the surface reads its geometry back by, and the
/// inspector prints.
pub(crate) const LAUNCHER: &str = "Launcher";
pub(crate) const SEARCH_BAR: &str = "Search bar";
pub(crate) const QUERY_FIELD: &str = "Query field";
pub(crate) const CHIP: &str = "Pasted chip";
pub(crate) const BODY: &str = "Launcher body";
pub(crate) const LIST: &str = "Launcher list";
pub(crate) const HEADING: &str = "Section heading";
pub(crate) const ROW: &str = "Launcher row";
pub(crate) const NOT_SENT: &str = "Not sent row";
pub(crate) const BAND: &str = "Progress band";
pub(crate) const PINS: &str = "Pinned strip";
pub(crate) const PIN: &str = "Pinned chip";
pub(crate) const TILE: &str = "New tile";
pub(crate) const LINK: &str = "Launcher link";
pub(crate) const OFFER: &str = "Reading offer";
pub(crate) const FOOTER: &str = "Launcher footer";

const fn recipe(name: &'static str, base: Look, selected: Look, hover: Look) -> StateRecipe {
    StateRecipe {
        name,
        base,
        selected,
        hover,
        pressed: Look::NONE,
        selected_hover: selected,
        selected_pressed: Look::NONE,
        disabled: base,
        focus: None,
    }
}

/// A row: its plate while the keyboard is on it, a tint under the pointer.
static ROW_STATES: StateRecipe = recipe(
    "launcher row",
    Look::NONE,
    Look::bg(Surface::Selected),
    Look::bg(Surface::Hover),
);
/// The same row while a newer answer is on its way: it keeps its plate and
/// answers nothing, so the list does not flicker under every keystroke.
static ROW_WAITING: StateRecipe = recipe(
    "launcher row, waiting",
    Look::bg(Surface::Selected),
    Look::NONE,
    Look::NONE,
);
/// A button in the header or the footer.
static CONTROL_STATES: StateRecipe = recipe(
    "launcher control",
    Look::NONE,
    Look::bg(Surface::Chip),
    Look::bg(Surface::Hover),
);
/// A pinned chip.
static PIN_STATES: StateRecipe = recipe(
    "launcher pin",
    Look::bg(Surface::Chip),
    Look::bg(Surface::Selected),
    Look::bg(Surface::Hover),
);

/// A heading over a run of rows.
pub(crate) struct Heading {
    pub part: &'static str,
    pub words: Word,
    /// The quiet button at its end, and how a screen reader names it.
    pub action: Option<HeadingAction>,
    /// What the keys do to its rows.
    pub hint: Option<String>,
}

pub(crate) struct HeadingAction {
    pub key: Key,
    pub words: Word,
    pub spoken: Word,
}

/// Something that can be started.
pub(crate) struct Tile {
    pub key: Key,
    pub glyph: char,
    pub title: Word,
    /// The line under it, where there is room for one.
    pub detail: Option<Word>,
    /// What it starts when nobody chooses otherwise.
    pub default: String,
    pub chord: Option<KeyChipLeaf>,
    pub spoken: String,
    pub selected: bool,
}

/// One row of the list.
pub(crate) struct Row {
    pub key: Key,
    /// What a screen reader hears.
    pub spoken: String,
    /// The keyboard is on it.
    pub selected: bool,
    /// An older answer's row, shown until the newer one arrives.
    pub waiting: bool,
    /// What is in it; `None` for a row out of sight.
    pub content: Option<RowContent>,
}

pub(crate) struct RowContent {
    pub mark: Mark,
    pub title: Words,
    pub title_w: f32,
    pub excerpt: Option<Excerpt>,
    /// A date read from the words, on its own chip.
    pub due: Option<String>,
    pub place: Words,
    pub place_w: f32,
    /// The keys that do the same without going to it.
    pub chord: Option<KeyChipLeaf>,
}

/// Words no chat took, and the two things to do with them.
pub(crate) struct NotSentRow {
    pub key: Key,
    pub delete: Key,
    pub title: String,
    /// Where the chat was to be, and what happened.
    pub detail: String,
    /// `↵`, while the keyboard is on it.
    pub chord: Option<KeyChipLeaf>,
    pub selected: bool,
}

/// What is going on, in the list's place.
pub(crate) struct Band {
    pub glyph: char,
    pub title: String,
    pub detail: Option<String>,
    /// The way to stop it, with the key that does.
    pub stop: Option<Option<KeyChipLeaf>>,
}

pub(crate) struct Pin {
    pub key: Key,
    pub mark: Mark,
    /// `None` for a pin shown as its icon alone; its name is still read out.
    pub label: Option<String>,
    pub spoken: String,
    pub selected: bool,
}

pub(crate) struct Link {
    pub key: Key,
    pub words: Word,
    pub glyph: Option<char>,
}

/// The line under a tab's start page.
pub(crate) struct StartLine {
    pub links: Vec<Link>,
    pub tabs: Key,
    pub tabs_chord: Option<KeyChipLeaf>,
}

/// One part of the list, from the top.
pub(crate) enum Section {
    Heading(Heading),
    /// Words in the list's place: a verdict, or why there is none yet.
    Message {
        title: String,
        detail: Option<String>,
    },
    /// A quiet line, under a heading with nothing in it.
    Note(String),
    NotSent(Vec<NotSentRow>),
    Band(Band),
    Pins(Vec<Pin>),
    Tiles(Vec<Tile>),
    Rows(Vec<Row>),
    Links(Vec<Link>),
    Start(StartLine),
}

pub(crate) struct OfferSpec {
    pub words: OfferWords,
    pub buttons: Vec<OfferButton>,
}

pub(crate) struct OfferButton {
    pub key: Key,
    pub label: &'static str,
    pub style: koru_ui::ActionStyle,
    pub width: f32,
}

pub(crate) struct Footer {
    /// Where the search is looking, cut to its room, and in full for a screen
    /// reader.
    pub scope: String,
    pub scope_spoken: String,
    pub scope_glyph: char,
    /// Pressing it opens a menu; otherwise it switches between two scopes.
    pub scope_menu: bool,
    pub destination: Option<Destination>,
    /// Some workspaces are left out of it.
    pub narrowed: bool,
    pub open: bool,
    pub reset: bool,
    /// The way to look in every workspace, spelled out.
    pub widen: bool,
    /// What the keys do to the row they are on.
    pub hint: Option<String>,
}

/// The workspace new things go to.
pub(crate) struct Destination {
    pub name: String,
    /// The name, cut to its room.
    pub shown: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub open: bool,
}

/// Something pasted, before the words about it.
pub(crate) struct Chip {
    pub glyph: char,
    pub name: String,
    /// The name, cut to its room.
    pub shown: String,
}

/// How the parts stand in a tab: a column this wide, this far down the page.
#[derive(Clone, Copy)]
pub(crate) struct Page {
    pub column: f32,
    pub air: f32,
}

/// Everything the surface shows.
pub(crate) struct Spec {
    /// `None` in the floating panel, whose parts reach its edges.
    pub page: Option<Page>,
    pub chip: Option<Chip>,
    /// Something is typed, so the glass is lit.
    pub typed: bool,
    pub sort_glyph: char,
    pub sort_name: String,
    pub sort_chosen: bool,
    pub warning: Option<String>,
    pub sections: Vec<Section>,
    pub scroll: f32,
    pub row_height: f32,
    pub offer: Option<OfferSpec>,
    /// `None` on a tab's start page.
    pub footer: Option<Footer>,
}

/// `child` in the middle of the page, as wide as its column.
fn centred(name: &'static str, child: El, page: Page) -> El {
    row(name)
        .child(boxed("Margin").fill())
        .child(child.w(Length::Runtime(page.column, "LAUNCHER_COLUMN")))
        .child(boxed("Margin").fill())
}

pub(crate) fn tree(spec: Spec) -> El {
    let page = spec.page;
    let mut root = col(LAUNCHER)
        .id(ROOT_KEY)
        .semantics(Role::Group)
        .name(Word::LchName);
    root = match page {
        Some(page) => root
            .child(boxed("Air").h(Length::Runtime(page.air, "LAUNCHER_AIR")))
            .child(centred("Search line", search_bar(&spec), page))
            .child(boxed("Air").h(Space::S2)),
        None => root.child(search_bar(&spec)).child(divider(Line::Divider)),
    };
    if let Some(message) = spec.warning {
        root = root.child(
            leaf("Warning", WarningLeaf(message.clone()))
                .semantic()
                .h(WARNING_HEIGHT)
                .id(WARNING_KEY)
                .semantics(Role::Group)
                .name_text(message),
        );
    }
    let mut list = col(LIST).pad_y(Space::S2_5).gap(Space::S0_5);
    for (at, section) in spec.sections.into_iter().enumerate() {
        list = list.children(section_of(section, at == 0, spec.row_height));
    }
    let list = match page {
        Some(page) => centred("Page", list, page),
        None => list.pad_x(Space::S2_5),
    };
    root = root.child(
        scroll_y(BODY)
            .fill()
            .id(BODY_KEY)
            .semantics(Role::List)
            .name(Word::LchResults)
            .offset(spec.scroll)
            .scrollbar()
            .child(list),
    );
    if let Some(offer) = spec.offer {
        root = root.child(divider(Line::Divider)).child(offer_band(offer));
    }
    if let Some(spec) = spec.footer {
        root = root.child(divider(Line::Divider)).child(footer(spec));
    }
    root
}

fn search_bar(spec: &Spec) -> El {
    let bar = match spec.page {
        Some(_) => row(SEARCH_BAR).h(BOX_HEIGHT).radius(Radius::L).id(BOX_KEY),
        None => row(SEARCH_BAR).h(HEADER_HEIGHT),
    };
    let height: Length = match spec.page {
        Some(_) => BOX_HEIGHT.into(),
        None => HEADER_HEIGHT.into(),
    };
    bar.pad_start(Space::S4)
        .pad_end(Space::S2_5)
        .items_center()
        .child(
            icon(icons::SEARCH, IconSize::M)
                .decorative()
                .ink(if spec.typed {
                    Ink::Accent
                } else {
                    Ink::Secondary
                })
                .named("Search icon"),
        )
        .children(spec.chip.as_ref().map(pasted_chip))
        .child(
            // The field itself is the surface's `TextInput`, drawn here by the
            // surface: it owns the caret, the selection and the drag.
            boxed(QUERY_FIELD)
                .fill()
                .h(height)
                .id(QUERY_KEY)
                .hit()
                .focusable()
                .action(Action::Focus)
                .semantics(Role::TextInput)
                .name(Word::LchSearchBox),
        )
        .children(spec.chip.is_none().then(|| sort_button(spec)))
}

fn sort_button(spec: &Spec) -> El {
    row("Sort button")
        .w(CONTROL_SIZE)
        .h(CONTROL_SIZE)
        .pad_x(Space::S2)
        .radius(Radius::M)
        .items_center()
        .states(&CONTROL_STATES)
        .id(SORT_KEY)
        .hit()
        .action(Action::Click)
        .semantics(Role::Button)
        .name_text(spec.sort_name.clone())
        .selected(spec.sort_chosen)
        .child(
            icon(spec.sort_glyph, IconSize::S)
                .decorative()
                .ink(if spec.sort_chosen {
                    Ink::Primary
                } else {
                    Ink::Secondary
                }),
        )
}

/// What was pasted, and the way to take it out.
fn pasted_chip(spec: &Chip) -> El {
    let lang = koru_i18n::current();
    row("Pasted").pad_start(Space::S2).items_center().child(
        row(CHIP)
            .h(PIN_HEIGHT)
            .pad_start(Space::S2)
            .pad_end(Space::S0_5)
            .gap(Space::S1_5)
            .radius(Radius::Full)
            .bg(Surface::Chip)
            .items_center()
            .id(CHIP_KEY)
            .semantics(Role::Group)
            .name_text(spec.name.clone())
            .child(
                icon(spec.glyph, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary)
                    .named("Pasted icon"),
            )
            .child(
                text(spec.shown.clone())
                    .named("Pasted name")
                    .role(roles::META)
                    .ink(Ink::Primary),
            )
            .child(
                row("Remove button")
                    .pad(Space::S1)
                    .radius(Radius::Full)
                    .items_center()
                    .states(&CONTROL_STATES)
                    .id(REMOVE_KEY)
                    .hit()
                    .action(Action::Click)
                    .semantics(Role::Button)
                    .name_text(koru_i18n::fill(
                        koru_i18n::t(lang, Word::LchRemovePasted),
                        &[&spec.name],
                    ))
                    .child(
                        icon(icons::WINDOW_CLOSE, IconSize::XS)
                            .decorative()
                            .ink(Ink::Secondary),
                    ),
            ),
    )
}

fn section_of(section: Section, first: bool, row_height: f32) -> Vec<El> {
    match section {
        Section::Heading(heading) => vec![heading_line(heading, first)],
        Section::Message { title, detail } => {
            let spoken = match &detail {
                Some(detail) => format!("{title}. {detail}"),
                None => title.clone(),
            };
            let mut words = col("Message")
                .pad_x(Space::S2_5)
                .pad_y(Space::S2)
                .gap(Space::S1)
                .id(MESSAGE_KEY)
                .semantics(Role::ListItem)
                .name_text(spoken)
                .child(
                    text(title)
                        .named("Message title")
                        .role(roles::ROW)
                        .wrap()
                        .ink(Ink::Primary),
                );
            if let Some(detail) = detail {
                words = words.child(
                    text(detail)
                        .named("Message detail")
                        .role(roles::META)
                        .wrap()
                        .ink(Ink::Secondary),
                );
            }
            vec![words]
        }
        Section::Note(words) => vec![
            text(words)
                .named("Note")
                .role(roles::META)
                .ink(Ink::Secondary)
                .wrap()
                .pad_x(Space::S2_5)
                .pad_y(Space::S1),
        ],
        Section::NotSent(rows) => rows.into_iter().map(not_sent_row).collect(),
        Section::Band(spec) => vec![band(spec)],
        Section::Pins(pins) => vec![
            // Chips that do not fit are reached with the arrows all the same;
            // the strip is one line whatever the window holds.
            row(PINS)
                .h(PIN_HEIGHT)
                .pad_x(Space::S2)
                .gap(Space::S2)
                .items_center()
                .children(pins.into_iter().map(pin)),
        ],
        Section::Tiles(tiles) => tile_lines(tiles),
        Section::Start(start) => vec![
            boxed("Air").h(Space::S4),
            divider(Line::Divider),
            start_line(start),
        ],
        Section::Rows(rows) => rows.into_iter().map(|r| list_row(r, row_height)).collect(),
        Section::Links(links) => links
            .into_iter()
            .map(|spec| link(spec, Ink::Accent))
            .collect(),
    }
}

fn heading_line(spec: Heading, first: bool) -> El {
    let words = text(koru_i18n::t(koru_i18n::current(), spec.words))
        .named(HEADING)
        .role(roles::HINT)
        .ink(Ink::Hint)
        .pad_x(Space::S2)
        .pad_top(if first { Space::S1 } else { Space::S2_5 })
        .pad_bottom(Space::S1)
        .id(Key::surface(SURFACE, spec.part))
        .semantics(Role::Heading)
        .name(spec.words);
    if let Some(hint) = spec.hint {
        return row("Heading line")
            .items_end()
            .child(words)
            .child(koru_draw::el::spacer())
            .child(
                text(hint)
                    .named("Heading hint")
                    .role(roles::HINT)
                    .ink(Ink::Hint)
                    .pad_x(Space::S2)
                    .pad_bottom(Space::S1),
            );
    }
    let Some(action) = spec.action else {
        return words;
    };
    row("Heading line")
        .items_end()
        .child(words)
        .child(koru_draw::el::spacer())
        .child(
            row("Heading action")
                .pad_x(Space::S2)
                .pad_y(Space::S1)
                .radius(Radius::M)
                .items_center()
                .states(&CONTROL_STATES)
                .id(action.key)
                .hit()
                .action(Action::Click)
                .semantics(Role::Button)
                .name(action.spoken)
                .child(
                    text(koru_i18n::t(koru_i18n::current(), action.words))
                        .named("Heading action words")
                        .role(roles::HINT)
                        .ink(Ink::Secondary),
                ),
        )
}

/// The New tiles, two to a line. A build without one of them leaves no hole
/// but the last.
fn tile_lines(tiles: Vec<Tile>) -> Vec<El> {
    let mut lines = Vec::new();
    let mut tiles = tiles.into_iter();
    while let Some(first) = tiles.next() {
        let second = tiles
            .next()
            .map_or_else(|| boxed("No tile").fill(), |spec| tile(spec).fill());
        lines.push(
            row("New line")
                .gap(Space::S2)
                .child(tile(first).fill())
                .child(second),
        );
    }
    lines
}

fn tile(spec: Tile) -> El {
    let lit = |ink| if spec.selected { Ink::Accent } else { ink };
    let lang = koru_i18n::current();
    let title = text(koru_i18n::t(lang, spec.title))
        .named("Tile title")
        .role(roles::ROW)
        .ink(lit(Ink::Primary))
        .truncate();
    let (height, words) = match spec.detail {
        Some(detail) => (
            TALL_TILE_HEIGHT,
            col("Tile words").fill().child(title).child(
                text(koru_i18n::t(lang, detail))
                    .named("Tile detail")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            ),
        ),
        None => (TILE_HEIGHT, title.fill()),
    };
    let mut el = row(TILE)
        .h(height)
        .pad_x(Space::S2_5)
        .gap(Space::S2_5)
        .radius(Radius::M)
        .items_center()
        .states(&ROW_STATES)
        .id(spec.key)
        .hit()
        .action(Action::Click)
        .semantics(Role::Button)
        .name_text(spec.spoken)
        .selected(spec.selected)
        .child(
            icon(spec.glyph, IconSize::M)
                .decorative()
                .ink(lit(Ink::Secondary))
                .named("Tile icon"),
        )
        .child(words);
    if !spec.default.is_empty() {
        el = el.child(
            text(spec.default)
                .named("Tile default")
                .role(roles::META)
                .ink(Ink::Secondary),
        );
    }
    if let Some(chord) = spec.chord {
        el = el.child(leaf("Tile chord", chord).decorative());
    }
    el
}

/// What else a new tab leads to: bringing things in, the guide, the open tabs.
fn start_line(spec: StartLine) -> El {
    let mut line = row("Start line")
        .h(START_HEIGHT)
        .gap(Space::S2)
        .items_center()
        .children(
            spec.links
                .into_iter()
                .map(|spec| link(spec, Ink::Secondary)),
        )
        .child(koru_draw::el::spacer());
    let mut tabs = row("Open tabs")
        .h(LINK_HEIGHT)
        .pad_x(Space::S1_5)
        .gap(Space::S2)
        .radius(Radius::M)
        .items_center()
        .states(&CONTROL_STATES)
        .id(spec.tabs)
        .hit()
        .action(Action::Click)
        .semantics(Role::Button)
        .name(Word::LchViewOpenTabs)
        .child(
            text(koru_i18n::t(koru_i18n::current(), Word::LchViewOpenTabs))
                .named("Open tabs words")
                .role(roles::META)
                .ink(Ink::Secondary),
        );
    if let Some(chord) = spec.tabs_chord {
        tabs = tabs.child(leaf("Open tabs chord", chord).decorative());
    }
    line = line.child(tabs);
    line
}

fn list_row(spec: Row, height: f32) -> El {
    let states = if spec.waiting && spec.selected {
        &ROW_WAITING
    } else {
        &ROW_STATES
    };
    let mut el = row(ROW)
        .h(koru_draw::el::Length::Runtime(height, "LAUNCHER_ROW_H"))
        .pad_x(Space::S2_5)
        .gap(Space::S2_5)
        .radius(Radius::M)
        .items_center()
        .states(states)
        .id(spec.key)
        .hit()
        .action(Action::Click)
        .semantics(Role::ListItem)
        .name_text(spec.spoken)
        .selected(spec.selected)
        .disabled(spec.waiting);
    let Some(content) = spec.content else {
        return el;
    };
    el = el.child(mark(content.mark, spec.selected)).child(line(
        "Row title",
        content.title,
        content.title_w,
        true,
    ));
    el = match content.excerpt {
        Some(excerpt) => el.child(
            leaf("Row excerpt", ExcerptLeaf(excerpt))
                .decorative()
                .fill(),
        ),
        None => el.child(koru_draw::el::spacer()),
    };
    if let Some(due) = content.due {
        el = el.child(
            row("Due chip")
                .h(DUE_HEIGHT)
                .pad_x(Space::S2)
                .gap(Space::S1)
                .radius(Radius::Full)
                .bg(Surface::Chip)
                .items_center()
                .child(
                    icon(icons::DATE, IconSize::S)
                        .decorative()
                        .ink(Ink::Secondary)
                        .named("Due icon"),
                )
                .child(
                    text(due)
                        .named("Due words")
                        .role(roles::META)
                        .ink(Ink::Primary),
                ),
        );
    }
    if content.place_w > 0.0 {
        el = el.child(line("Row place", content.place, content.place_w, false));
    }
    if let Some(chord) = content.chord {
        el = el.child(leaf("Row chord", chord).decorative());
    }
    el
}

/// Two lines of words that share what room there is.
fn two_lines(title: String, detail: Option<String>, ink: Ink) -> El {
    let mut words = col("Words").fill().child(
        text(title)
            .named("Title")
            .role(roles::ROW)
            .ink(ink)
            .truncate(),
    );
    if let Some(detail) = detail {
        words = words.child(
            text(detail)
                .named("Detail")
                .role(roles::META)
                .ink(Ink::Secondary)
                .truncate(),
        );
    }
    words
}

fn not_sent_row(spec: NotSentRow) -> El {
    let lit = |ink| if spec.selected { Ink::Accent } else { ink };
    let mut el = row(NOT_SENT)
        .h(NOT_SENT_HEIGHT)
        .pad_x(Space::S2_5)
        .gap(Space::S2_5)
        .radius(Radius::M)
        .items_center()
        .states(&ROW_STATES)
        .id(spec.key)
        .hit()
        .action(Action::Click)
        .semantics(Role::ListItem)
        .name_text(format!("{}, {}", spec.title, spec.detail))
        .selected(spec.selected)
        .child(
            icon(icons::WARNING, IconSize::M)
                .decorative()
                .ink(lit(Ink::Secondary))
                .named("Not sent icon"),
        )
        .child(two_lines(spec.title, Some(spec.detail), lit(Ink::Primary)));
    if let Some(chord) = spec.chord {
        el = el.child(leaf("Not sent chord", chord).decorative());
    }
    el.child(
        row("Delete button")
            .w(CONTROL_SIZE)
            .h(CONTROL_SIZE)
            .pad_x(Space::S2)
            .radius(Radius::M)
            .items_center()
            .states(&CONTROL_STATES)
            .id(spec.delete)
            .hit()
            .action(Action::Click)
            .semantics(Role::Button)
            .name(Word::MenuDelete)
            .child(
                icon(icons::WINDOW_CLOSE, IconSize::S)
                    .decorative()
                    .ink(Ink::Secondary),
            ),
    )
}

/// What is going on. A screen reader hears it as one line.
fn band(spec: Band) -> El {
    let spoken = match &spec.detail {
        Some(detail) => format!("{}. {detail}", spec.title),
        None => spec.title.clone(),
    };
    let mut el = row(BAND)
        .pad_x(Space::S4)
        .pad_y(Space::S3)
        .gap(Space::S3)
        .radius(Radius::M)
        .bg(Surface::Chip)
        .items_center()
        .id(PROGRESS_KEY)
        .semantics(Role::ListItem)
        .name_text(spoken)
        .child(
            icon(spec.glyph, IconSize::M)
                .decorative()
                .ink(Ink::Accent)
                .named("Progress icon"),
        )
        .child(two_lines(spec.title, spec.detail, Ink::Primary));
    if let Some(chord) = spec.stop {
        let mut stop = row("Stop button")
            .h(CONTROL_SIZE)
            .pad_x(Space::S2)
            .gap(Space::S2)
            .radius(Radius::M)
            .items_center()
            .states(&CONTROL_STATES)
            .id(STOP_KEY)
            .hit()
            .action(Action::Click)
            .semantics(Role::Button)
            .name(Word::TerminalCancel)
            .child(
                text(koru_i18n::t(koru_i18n::current(), Word::TerminalCancel))
                    .named("Stop words")
                    .role(roles::META)
                    .ink(Ink::Secondary),
            );
        if let Some(chord) = chord {
            stop = stop.child(leaf("Stop chord", chord).decorative());
        }
        el = el.child(stop);
    }
    el
}

fn mark(mark: Mark, lit: bool) -> El {
    leaf(
        "Row mark",
        MarkLeaf {
            mark,
            ink: if lit { Ink::Accent } else { Ink::Secondary },
        },
    )
    .decorative()
}

fn line(name: &'static str, words: Words, width: f32, title: bool) -> El {
    leaf(
        name,
        LineLeaf {
            words,
            width,
            role: if title { roles::ROW } else { roles::META },
            ink: if title { Ink::Primary } else { Ink::Secondary },
        },
    )
    .decorative()
}

fn pin(spec: Pin) -> El {
    let mut el = row(PIN)
        .h(PIN_HEIGHT)
        .pad_x(Space::S2)
        .gap(Space::S1_5)
        .radius(Radius::M)
        .items_center()
        .states(&PIN_STATES)
        .id(spec.key)
        .hit()
        .action(Action::Click)
        .semantics(Role::Button)
        .name_text(spec.spoken)
        .selected(spec.selected)
        .child(mark(spec.mark, spec.selected));
    if let Some(label) = spec.label {
        el = el.child(text(label).named("Pin title").role(roles::META));
    }
    el
}

fn link(spec: Link, ink: Ink) -> El {
    let mut el = row(LINK)
        .h(LINK_HEIGHT)
        .pad_x(Space::S2_5)
        .gap(Space::S1_5)
        .radius(Radius::M)
        .items_center()
        .states(&CONTROL_STATES)
        .id(spec.key)
        .hit()
        .action(Action::Click)
        .semantics(Role::Button)
        .name(spec.words);
    if let Some(glyph) = spec.glyph {
        el = el.child(
            icon(glyph, IconSize::S)
                .decorative()
                .ink(ink)
                .named("Link icon"),
        );
    }
    el.child(
        text(koru_i18n::t(koru_i18n::current(), spec.words))
            .named("Link words")
            .role(if spec.glyph.is_some() {
                roles::META
            } else {
                roles::ROW
            })
            .ink(ink),
    )
}

/// **The one line about pictures and scans**: its sentence, and its answers
/// at the end. One height whatever it says, so nothing above it moves.
fn offer_band(spec: OfferSpec) -> El {
    let spoken = spec.words.sentence.clone();
    let mut band = row(OFFER)
        .h(OFFER_HEIGHT)
        .bg(Surface::Raised)
        .pad_x(Space::S4)
        .gap(Space::S2_5)
        .items_center()
        .id(OFFER_KEY)
        .semantics(Role::Group)
        .name_text(spoken)
        .child(
            leaf("Offer words", spec.words)
                .decorative()
                .fill()
                .h(OFFER_HEIGHT),
        );
    for button in spec.buttons {
        band = band.child(
            leaf(
                "Offer button",
                ButtonLeaf {
                    label: button.label,
                    style: button.style,
                    width: button.width,
                },
            )
            .semantic()
            .id(button.key)
            .hit()
            .focusable()
            .action(Action::Click)
            .semantics(Role::Button)
            .name_text(button.label),
        );
    }
    band
}

fn footer(spec: Footer) -> El {
    let mut scope = row("Search scope")
        .h(FOOTER_CONTROL)
        .pad_x(Space::S1_5)
        .gap(Space::S1_5)
        .radius(Radius::M)
        .items_center()
        .states(&CONTROL_STATES)
        .id(SCOPE_KEY)
        .hit()
        .action(Action::Click)
        .semantics(Role::Button)
        .name_text(spec.scope_spoken)
        .selected(spec.narrowed || spec.open)
        .child(
            icon(spec.scope_glyph, IconSize::S)
                .decorative()
                .ink(Ink::Accent),
        )
        .child(
            text(spec.scope)
                .named("Scope name")
                .role(roles::META)
                .ink(Ink::Primary),
        );
    if spec.scope_menu {
        scope = scope.child(opens_a_menu());
    }
    let mut foot = row(FOOTER)
        .h(FOOTER_HEIGHT)
        .bg(Surface::Raised)
        .pad_x(Space::S2)
        .gap(Space::S1)
        .items_center()
        .child(scope);
    if spec.reset {
        foot = foot.child(foot_link("Reset filters", RESET_KEY, Word::LchReset));
    }
    foot = foot.child(koru_draw::el::spacer());
    if let Some(hint) = spec.hint {
        foot = foot.child(
            text(hint)
                .named("Key hint")
                .role(roles::HINT)
                .ink(Ink::Hint)
                .pad_end(Space::S1_5),
        );
    }
    if spec.widen {
        foot = foot.child(foot_link("Widen search", WIDEN_KEY, Word::LchSearchAll));
    }
    if let Some(destination) = spec.destination {
        foot = foot.child(destination_control(destination));
    }
    foot
}

/// The arrow of a control that opens a menu.
fn opens_a_menu() -> El {
    icon(icons::CARET_DOWN, IconSize::XS)
        .decorative()
        .ink(Ink::Hint)
}

/// *New items go to* a workspace, and the way to choose another.
fn destination_control(spec: Destination) -> El {
    let lang = koru_i18n::current();
    let words = koru_i18n::t(lang, Word::LchNewItemsGoTo);
    row("New items go to")
        .h(FOOTER_CONTROL)
        .pad_x(Space::S1_5)
        .gap(Space::S1_5)
        .radius(Radius::M)
        .items_center()
        .states(&CONTROL_STATES)
        .id(DESTINATION_KEY)
        .hit()
        .action(Action::Click)
        .semantics(Role::Button)
        .name_text(format!("{words} {}", spec.name))
        .selected(spec.open)
        .child(
            text(words)
                .named("Destination label")
                .role(roles::META)
                .ink(Ink::Hint),
        )
        .child(
            leaf(
                "Destination tile",
                WorkspaceTileLeaf {
                    icon: spec.icon,
                    color: spec.color,
                    name: spec.name,
                    side: TILE_SIDE.value,
                },
            )
            .decorative(),
        )
        .child(
            text(spec.shown)
                .named("Destination name")
                .role(roles::META)
                .ink(Ink::Primary),
        )
        .child(opens_a_menu())
}

/// A word in the footer that can be pressed.
fn foot_link(name: &'static str, key: Key, words: Word) -> El {
    row(name)
        .h(FOOTER_CONTROL)
        .pad_x(Space::S1_5)
        .radius(Radius::M)
        .items_center()
        .states(&CONTROL_STATES)
        .id(key)
        .hit()
        .action(Action::Click)
        .semantics(Role::Button)
        .name(words)
        .child(
            text(koru_i18n::t(koru_i18n::current(), words))
                .role(roles::META)
                .ink(Ink::Accent),
        )
}

#[cfg(test)]
mod tests;
