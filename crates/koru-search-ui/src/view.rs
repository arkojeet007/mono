// SPDX-License-Identifier: MPL-2.0

//! **What the surface shows, as a [`Spec`], and the frame it is kept in.**
//!
//! Drawing, a press, a scroll, a reveal and the accessibility tree all read one
//! [`Laid`]: there is no second arithmetic to agree with it.

use std::cell::RefCell;
use std::collections::HashSet;

use koru_draw::el::{El, Frame, FrameCx, HitRegion, Interaction, Key as ElKey, SemNode, TextCache};
use koru_draw::scrollbar::ScrollbarGeom;
use koru_i18n::{Key as Word, fill, t};
use koru_ui::el_leaves::KeyChipLeaf;
use koru_ui::highlighted_text::valid_spans;

use crate::elements::{
    self, BODY_KEY, Band, Chip, Destination, Excerpt, Footer, Heading, HeadingAction, Lead, Link,
    Mark, NotSentRow, OfferButton, OfferSpec, Page, Pin, Row, RowContent, Section, Spec, StartLine,
    Tile, Words,
};
use crate::home::{ShownRecent, pin_parts};
use crate::offer::band::offer_style;
use crate::*;

/// What pressing a target does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    Stop(Stop),
    Sort,
    Scope,
    /// Choosing where new things go.
    Destination,
    /// Koru has no profile yet, and can be set up.
    SetUp,
    Reset,
    Elsewhere(Elsewhere),
    Offer(usize),
    ClearRecent,
    /// Read the workspace's folders on disk again.
    RefreshFolders,
    Command(Command),
    OpenTabs,
    /// Delete words no chat took.
    ThrowAway(usize),
    /// Take out what was pasted.
    RemovePasted,
    StopSaving,
}

/// The places left to look when a query finds nothing here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Elsewhere {
    AllWorkspaces,
    Archived,
    Deleted,
}

/// The surface laid out: its tree, and where everything in it is.
pub(crate) struct Built {
    pub tree: El,
    pub frame: Frame,
}

/// **What the surface keeps of its last frame**: where its targets are, what
/// they do, and what it says to a screen reader.
///
/// Plain values, not the [`Frame`]: a host may hold the surface behind a lock
/// that other threads take too, and a laid-out line belongs to the thread that
/// set it.
#[derive(Default)]
pub(crate) struct Laid {
    places: HashMap<ElKey, Rect>,
    hits: Vec<HitRegion>,
    presses: Vec<(ElKey, Press)>,
    bar: Option<ScrollbarGeom>,
    /// How far the list reaches past the bottom of its viewport.
    below: f32,
    semantics: Vec<SemNode>,
    /// Counts the frames that said something else than the one before.
    spoken: u64,
}

impl Laid {
    fn of(frame: &Frame, presses: Vec<(ElKey, Press)>) -> Self {
        let below = frame
            .node(BODY_KEY)
            .and_then(|body| body.scroll.map(|(all, at)| all - at - body.rect.h));
        Self {
            places: frame
                .nodes
                .iter()
                .filter_map(|node| Some((node.key?, node.rect)))
                .collect(),
            hits: frame.hits(),
            presses,
            bar: frame.scrollbar(BODY_KEY),
            below: below.unwrap_or_default(),
            semantics: frame.semantics(),
            spoken: 0,
        }
    }
}

thread_local! {
    /// The lines set in type lately, by every surface this thread draws.
    static LINES: RefCell<TextCache> = RefCell::default();
}

/// A wait this long is said; a shorter one would only flash.
const SAY_SEARCHING_AFTER: Duration = Duration::from_millis(400);
/// How far past the viewport a row is still set in type: a wheel notch, so a
/// scroll never shows an empty row before the next frame.
const OVERSCAN: f32 = 240.0;

/// FNV-1a over `text`: one id, one key, in every frame.
fn stable_id(text: &str) -> u128 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    u128::from(hash)
}

/// Collects a spec's rows: their keys, what they do, and which are in sight.
struct Builder {
    presses: Vec<(ElKey, Press)>,
    used: HashSet<u128>,
    current: Option<Stop>,
    /// Where the next section starts in the list. An estimate: it only decides
    /// what is set in type, with [`OVERSCAN`] to spare.
    y: f32,
    seen: (f32, f32),
    row_height: f32,
}

impl Builder {
    /// A key of `part` for `id`, told apart when two rows share an id.
    fn key(&mut self, id: &str, part: &'static str) -> ElKey {
        let mut id = stable_id(id);
        while !self.used.insert(id) {
            id = id.wrapping_add(1 << 64);
        }
        ElKey::model(id, part)
    }

    fn press(&mut self, key: ElKey, press: Press) -> ElKey {
        self.presses.push((key, press));
        key
    }

    fn row_in_sight(&mut self) -> bool {
        let top = self.y;
        self.y += self.row_height + 2.0;
        self.y >= self.seen.0 && top <= self.seen.1
    }
}

impl LauncherSurface {
    /// A row's height at the app's density.
    pub(crate) fn row_height() -> f32 {
        match theme::density() {
            theme::Density::Compact => 32.0,
            theme::Density::Normal | theme::Density::Comfortable => 35.0,
        }
    }

    /// How wide a line of the list is.
    fn list_width(&self) -> f32 {
        match self.page_frame() {
            Some(page) => page.column,
            None => self.viewport.0 - 20.0,
        }
    }

    /// Where a tab's column stands. The air over it gives way first when the
    /// window is short.
    fn page_frame(&self) -> Option<Page> {
        (self.frame == LauncherFrame::NewTab).then(|| Page {
            column: (self.viewport.0 - 48.0).clamp(1.0, 640.0),
            air: (self.viewport.1 - 500.0).clamp(12.0, 64.0),
        })
    }

    /// The height the list has to itself, or a little more.
    fn body_height(&self) -> f32 {
        let warning = if self.warning_message().is_some() {
            WARNING_H
        } else {
            0.0
        };
        let offer = if self.offer_view().is_some() {
            elements::OFFER_HEIGHT.value
        } else {
            0.0
        };
        (self.viewport.1 - HEADER_H - FOOTER_H - warning - offer).max(0.0)
    }

    /// Lay the surface out as it is now, and keep what the pointer, the
    /// keyboard and a screen reader ask of it.
    pub(crate) fn lay_out(&mut self) -> Built {
        let before = self.scroll;
        let built = self.lay_out_once();
        if (before - self.scroll).abs() < OVERSCAN * 0.5 {
            return built;
        }
        // The list got shorter and the frame stopped where it ends, so the
        // rows in sight are other rows: once more, from there.
        self.lay_out_once()
    }

    fn lay_out_once(&mut self) -> Built {
        let (spec, presses) = self.spec();
        let tree = elements::tree(spec);
        let focused = self.offer_focus().and_then(|action| {
            let focused = Press::Offer(action);
            let found = presses.iter().find(|(_, press)| *press == focused);
            found.map(|(key, _)| *key)
        });
        let interaction = Interaction {
            hot: self.hot,
            pressed: self.scroll_drag.map(|_| BODY_KEY),
            focused,
        };
        let frame = LINES.with_borrow_mut(|lines| {
            tree.layout(
                &mut self.engine,
                lines,
                Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1),
                FrameCx::root().with_interaction(interaction),
            )
        });
        if let Some((_, offset)) = frame.node(BODY_KEY).and_then(|body| body.scroll) {
            self.scroll = offset;
        }
        let mut laid = Laid::of(&frame, presses);
        laid.spoken = self.laid.spoken + u64::from(laid.semantics != self.laid.semantics);
        self.laid = laid;
        if self
            .hot
            .is_some_and(|key| !self.laid.places.contains_key(&key))
        {
            self.hot = None;
        }
        Built { tree, frame }
    }

    /// Where `key` is in the last frame; nowhere when it is not on it.
    pub(crate) fn rect_of(&self, key: ElKey) -> Rect {
        let nowhere = Rect::new(0.0, 0.0, 0.0, 0.0);
        self.laid.places.get(&key).copied().unwrap_or(nowhere)
    }

    /// What is under a point of the last frame: the last painted wins.
    pub(crate) fn target_at(&self, x: f32, y: f32) -> Option<ElKey> {
        let under = |hit: &&HitRegion| {
            let at = hit.region;
            x >= at.x && x < at.x + at.w && y >= at.y && y < at.y + at.h
        };
        self.laid.hits.iter().rev().find(under).map(|hit| hit.key)
    }

    pub(crate) fn press_of(&self, key: ElKey) -> Option<Press> {
        let of_key = self.laid.presses.iter().find(|(at, _)| *at == key);
        of_key.map(|(_, press)| *press)
    }

    pub(crate) fn key_of(&self, press: Press) -> Option<ElKey> {
        let of_press = self.laid.presses.iter().find(|(_, does)| *does == press);
        of_press.map(|(key, _)| *key)
    }

    pub(crate) fn scrollbar(&self) -> Option<ScrollbarGeom> {
        self.laid.bar
    }

    /// How much of the list is still under the bottom of its viewport.
    pub(crate) fn list_left_below(&self) -> f32 {
        self.laid.below
    }

    /// Scroll the list so the row the keyboard is on is whole.
    pub(crate) fn reveal_selected(&mut self) {
        let built = self.lay_out();
        let Some(stop) = self.current_stop() else {
            return;
        };
        // The first line brings its heading with it.
        if self
            .lines()
            .first()
            .is_some_and(|line| line.contains(&stop))
        {
            self.scroll = 0.0;
            return;
        }
        let offset = self
            .key_of(Press::Stop(stop))
            .and_then(|key| built.frame.reveal(key));
        if let Some((_, offset)) = offset {
            self.scroll = offset;
        }
    }

    /// **The surface for a screen reader**: the roles, names and places of
    /// everything on it, in reading order, in its own coordinates. A host adds
    /// its origin and its window's ids. Read from the frame that was drawn, so
    /// what is announced is what is there.
    pub fn semantics(&self) -> Vec<SemNode> {
        self.laid.semantics.clone()
    }

    /// Changes whenever [`semantics`](Self::semantics) would.
    pub fn semantics_revision(&self) -> u64 {
        self.laid.spoken
    }

    /// Where the keyboard is: the row the arrows went to, or the box while
    /// nothing but typing has happened.
    pub fn semantic_focus(&self) -> ElKey {
        self.selected
            .filter(|chosen| self.current_stop() == Some(*chosen))
            .and_then(|stop| self.key_of(Press::Stop(stop)))
            .unwrap_or(elements::QUERY_KEY)
    }

    /// A screen reader goes to the row named `key`, as an arrow would.
    pub fn focus_semantic(&mut self, key: ElKey) -> bool {
        match self.press_of(key) {
            Some(Press::Stop(stop)) => {
                self.select(stop);
                self.reveal_selected();
                true
            }
            _ => key == elements::QUERY_KEY,
        }
    }

    /// A screen reader presses `key`, as a click on it would.
    pub fn press_semantic(&mut self, key: ElKey) -> bool {
        match self.press_of(key) {
            Some(press) => self.perform(press, Disposition::CurrentWindow),
            None => false,
        }
    }

    pub(crate) fn paint_tree(&mut self, canvas: &mut Scene, root: Affine, caret_on: bool) {
        let Built { tree, frame } = self.lay_out();
        let placeholder = self.placeholder_words();
        let edge = match self.offer_focus() {
            Some(_) => theme::p().control_border,
            None => theme::p().accent,
        };
        let query = &mut self.query;
        frame.paint_with_host(
            &tree,
            canvas,
            root,
            &mut self.engine,
            |node, scene, at, engine| {
                // The edge every field has, in the accent while it has the
                // caret. Not a focus ring: a press would hide that.
                if node.key == Some(elements::BOX_KEY) {
                    let Rect { x, y, w, h } = node.rect;
                    let radius = theme::Radius::L.px(theme::Profile::Desktop, w, h);
                    scene::stroke(
                        scene,
                        at,
                        edge,
                        theme::BORDER_W,
                        &scene::rrect(x, y, w, h, radius),
                    );
                }
                if node.key == Some(elements::QUERY_KEY) {
                    query.draw(
                        scene,
                        at,
                        engine,
                        node.rect,
                        InputStyle::bare(theme::role::ui()),
                        Some(&placeholder),
                        caret_on,
                    );
                }
            },
        );
    }

    /// The rows a filter just took away, struck through as they go.
    pub(crate) fn paint_exiting(&mut self, canvas: &mut Scene, root: Affine) {
        const TITLE_X: f32 = 46.0;
        let body = self.rect_of(BODY_KEY);
        let Some(first) = self
            .key_of(Press::Stop(Stop::Hit(0)))
            .map(|key| self.rect_of(key))
        else {
            return;
        };
        if self.exiting_hits.is_empty() || body.h <= 0.0 {
            return;
        }
        let now = Instant::now();
        let ink = theme::p().text_dim;
        canvas.push_clip_layer(
            Fill::NonZero,
            root,
            &scene::rect(body.x, body.y, body.w, body.h),
        );
        for (index, hit) in &self.exiting_hits {
            let Some(progress) = self.exiting.progress(&hit_key(hit), now) else {
                continue;
            };
            let collapse = ((progress.clamp(0.0, 1.0) - 0.38) / 0.62).clamp(0.0, 1.0);
            let y = first.y + (*index as f32 - collapse) * (first.h + 2.0);
            let alpha = 1.0 - collapse;
            let title = self
                .engine
                .elided(&hit.title, theme::role::row(), first.w * 0.6);
            let title = self.engine.simple_layout(&title, theme::role::row());
            let top = scene::centre_y_in(&title, Rect::new(first.x, y, first.w, first.h));
            let ink = ink.multiply_alpha(alpha);
            scene::draw_layout_first_line(canvas, root, &title, TITLE_X, top, Some(ink));
            scene::fill(
                canvas,
                root,
                ink.multiply_alpha(0.6),
                &scene::rect(TITLE_X, y + first.h * 0.5, title.width(), 1.0),
            );
        }
        canvas.pop_layer();
    }

    fn placeholder_words(&self) -> String {
        if self.pasted.is_some() {
            return t(koru_i18n::current(), Word::LchAddNote).to_owned();
        }
        self.placeholder
            .clone()
            .unwrap_or_else(|| t(koru_i18n::current(), Word::LchPlaceholder).to_owned())
    }

    /// Everything on the surface now, in words.
    fn spec(&mut self) -> (Spec, Vec<(ElKey, Press)>) {
        let lang = koru_i18n::current();
        let mut build = Builder {
            presses: vec![
                (elements::SORT_KEY, Press::Sort),
                (elements::SCOPE_KEY, Press::Scope),
                (elements::RESET_KEY, Press::Reset),
            ],
            used: HashSet::new(),
            current: self.current_stop(),
            y: 0.0,
            seen: (
                self.scroll - OVERSCAN,
                self.scroll + self.body_height() + OVERSCAN,
            ),
            row_height: Self::row_height(),
        };
        let sections = if self.progress.is_some() {
            self.progress_sections(&mut build)
        } else if self.needs_profile() {
            let key = ElKey::surface(elements::SURFACE, "set-up");
            vec![
                Section::Message {
                    title: t(lang, Word::LchNeedsProfile).to_owned(),
                    detail: None,
                },
                Section::Links(vec![Link {
                    key: build.press(key, Press::SetUp),
                    words: Word::LchSetUpKoru,
                    glyph: Some(icons::SPARKLE),
                }]),
            ]
        } else if self.pasted.is_some() {
            self.pasted_sections(&mut build)
        } else if self.query.is_empty() {
            self.home_sections(&mut build)
        } else {
            self.answer_sections(&mut build)
        };
        let offer = match self.view_mode() {
            ViewMode::Progress | ViewMode::PastedAttachment => None,
            _ => self.offer_spec(&mut build),
        };
        // A tab's start page ends with its own line, and looks nowhere yet.
        let footer = (self.progress.is_none()
            && !self.needs_profile()
            && (self.frame == LauncherFrame::Compact
                || !self.query.is_empty()
                || self.pasted.is_some()))
        .then(|| self.footer_spec());
        if footer.as_ref().is_some_and(|footer| footer.widen) {
            build.press(
                elements::WIDEN_KEY,
                Press::Elsewhere(Elsewhere::AllWorkspaces),
            );
        }
        if footer
            .as_ref()
            .is_some_and(|footer| footer.destination.is_some())
        {
            build.press(elements::DESTINATION_KEY, Press::Destination);
        }
        let spec = Spec {
            page: self.page_frame(),
            chip: self.pasted_chip(&mut build),
            typed: !self.query.is_empty() || self.pasted.is_some(),
            sort_glyph: sort_glyph(self.sort),
            sort_name: fill(t(lang, Word::LchSort), &[sort_name(self.sort)]),
            sort_chosen: self.sort != DEFAULT_SORT,
            warning: self.warning_message().map(str::to_owned),
            sections,
            scroll: self.scroll,
            row_height: build.row_height,
            offer,
            footer,
        };
        (spec, build.presses)
    }

    /// Before anything is typed: the pins, what can be started, what was
    /// opened, what was searched.
    fn home_sections(&mut self, build: &mut Builder) -> Vec<Section> {
        // The warning says why there is nothing; an empty page under it would
        // say there is nothing to find. What can be started needs no Store.
        if self.unavailable.is_some() && !self.launches() {
            return Vec::new();
        }
        let mut sections = Vec::new();
        if !self.not_sent.is_empty() {
            let hint = tooltip_chord("↵")
                .map(|key| fill(t(koru_i18n::current(), Word::LchNotSentHint), &[&key]));
            sections.push(Section::Heading(Heading {
                part: "not-sent",
                words: Word::LchNotSent,
                action: None,
                hint,
            }));
            sections.push(Section::NotSent(self.not_sent_rows(build)));
            build.y += 28.0;
        }
        if !self.pinned.is_empty() {
            sections.push(heading("pinned", Word::LchPinned));
            sections.push(Section::Pins(self.pins(build)));
            build.y += 56.0;
        }
        let tiles = self.tile_specs(build);
        if !tiles.is_empty() {
            sections.push(heading("new", Word::LauncherTitle));
            build.y += 28.0 + 56.0 * tiles.len().div_ceil(2) as f32;
            sections.push(Section::Tiles(tiles));
        }
        self.recent_sections(build, &mut sections);
        let searches = self.recent_query_count();
        if searches > 0 {
            sections.push(heading("recent-searches", Word::LchRecentSearches));
            build.y += 28.0;
            sections.push(Section::Rows(
                (0..searches)
                    .map(|index| self.recent_query_row(build, index))
                    .collect(),
            ));
        }
        if self.frame == LauncherFrame::NewTab {
            let links = [Command::Import, Command::Welcome].map(|command| Link {
                key: build.press(
                    ElKey::surface(elements::SURFACE, command.part()),
                    Press::Command(command),
                ),
                words: command.name(),
                glyph: Some(command.glyph()),
            });
            sections.push(Section::Start(StartLine {
                links: links.into(),
                tabs: build.press(
                    ElKey::surface(elements::SURFACE, "open-tabs"),
                    Press::OpenTabs,
                ),
                tabs_chord: self.chord_chip(koru_keys::show_hint(
                    koru_keys::ShortcutId::NextTab,
                    koru_keys::Section::Menu,
                )),
            }));
        }
        sections
    }

    /// What was opened. In the Launcher that is everything; in a search box,
    /// the documents opened lately.
    fn recent_sections(&mut self, build: &mut Builder, sections: &mut Vec<Section>) {
        let opened = self.landing_opened_count();
        let recents = self.shown_recents();
        let files = self.shown_directory_recents().len();
        build.y += 28.0;
        if self.launches() && (!recents.is_empty() || files > 0) {
            sections.push(Section::Heading(Heading {
                part: "recent",
                words: Word::HomeRecent,
                action: Some(HeadingAction {
                    key: build.press(
                        ElKey::surface(elements::SURFACE, "clear-recent"),
                        Press::ClearRecent,
                    ),
                    words: Word::LchClear,
                    spoken: Word::LchClearRecent,
                }),
                hint: None,
            }));
            let mut rows: Vec<Row> = recents
                .into_iter()
                .enumerate()
                .map(|(index, recent)| self.recent_row(build, index, recent))
                .collect();
            rows.extend((0..files).map(|index| self.recent_file_row(build, index)));
            sections.push(Section::Rows(rows));
        } else if opened > 0 {
            sections.push(heading("recent", Word::HomeRecent));
            sections.push(Section::Rows(
                (0..opened)
                    .map(|index| self.hit_row(build, index))
                    .collect(),
            ));
        } else if !self.launches() || self.recents.is_some() {
            // Said only once it is known: before the first answer the page
            // would tell a person with a full history that they have none.
            sections.push(heading("recent", Word::HomeRecent));
            sections.push(Section::Note(
                t(koru_i18n::current(), Word::LchNothingYet).to_owned(),
            ));
            build.y += 28.0;
            if self.launches() {
                let key = ElKey::surface(elements::SURFACE, "guide");
                sections.push(Section::Links(vec![Link {
                    key: build.press(key, Press::Command(Command::Welcome)),
                    words: Word::LchOpenGuide,
                    glyph: Some(icons::SPARKLE),
                }]));
                build.y += 30.0;
            }
        }
    }

    fn not_sent_rows(&mut self, build: &mut Builder) -> Vec<NotSentRow> {
        let lang = koru_i18n::current();
        let not_sent = self.not_sent.clone();
        not_sent
            .into_iter()
            .enumerate()
            .map(
                |(
                    at,
                    NotSent {
                        id,
                        words,
                        workspace,
                    },
                )| {
                    build.y += elements::NOT_SENT_HEIGHT.value + 2.0;
                    let stop = Stop::NotSent(at);
                    let key = build.key(&id, "not-sent");
                    let delete = build.key(&id, "not-sent-delete");
                    let selected = build.current == Some(stop);
                    let happened = t(lang, Word::LchChatNotOpened);
                    // One line, whatever was typed.
                    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
                    NotSentRow {
                        key: build.press(key, Press::Stop(stop)),
                        delete: build.press(delete, Press::ThrowAway(at)),
                        title: fill(t(lang, Word::LchNotSentNamed), &[&words]),
                        detail: match self.catalog.workspace_name(workspace) {
                            Some(name) => format!("{name}{}{happened}", row_text::SEPARATOR),
                            None => happened.to_owned(),
                        },
                        chord: self.chord_chip(selected.then(|| menu_chord("↵")).flatten()),
                        selected,
                    }
                },
            )
            .collect()
    }

    fn progress_sections(&mut self, build: &mut Builder) -> Vec<Section> {
        let Some(progress) = self.progress.clone() else {
            return Vec::new();
        };
        vec![Section::Band(match progress {
            Progress::Saving { title, detail } => {
                build.press(elements::STOP_KEY, Press::StopSaving);
                Band {
                    glyph: icons::CLOCK,
                    title,
                    detail: Some(detail),
                    stop: Some(self.chord_chip(menu_chord("Esc"))),
                }
            }
            Progress::Said { glyph, words } => Band {
                glyph,
                title: words,
                detail: None,
                stop: None,
            },
        })]
    }

    fn chord_chip(&mut self, chord: Option<String>) -> Option<KeyChipLeaf> {
        chord.map(|chord| KeyChipLeaf::new(&mut self.engine, chord))
    }

    fn tile_specs(&mut self, build: &mut Builder) -> Vec<Tile> {
        const DEFAULT_MAX: f32 = 96.0;
        let lang = koru_i18n::current();
        let tall = self.frame == LauncherFrame::NewTab;
        self.tiles()
            .into_iter()
            .map(|item| {
                let (title, detail) = item.words();
                let default = self.tile_default(item);
                let spoken = [t(lang, title), t(lang, detail), &default]
                    .into_iter()
                    .filter(|words| !words.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                let chord = self.tile_chord(item);
                Tile {
                    key: build.press(
                        ElKey::surface(elements::SURFACE, item.part()),
                        Press::Stop(Stop::New(item)),
                    ),
                    glyph: item.glyph(),
                    title,
                    detail: tall.then_some(detail),
                    default: self
                        .engine
                        .elided(&default, theme::role::meta(), DEFAULT_MAX)
                        .to_string(),
                    chord: self.chord_chip(chord),
                    spoken,
                    selected: build.current == Some(Stop::New(item)),
                }
            })
            .collect()
    }

    /// A file on disk opened lately: its name, and the folder it is in.
    fn recent_file_row(&mut self, build: &mut Builder, index: usize) -> Row {
        let recent = self.shown_directory_recents()[index].clone();
        let key = build.key(&format!("{:?}", recent.target), "recent-file");
        let key = build.press(key, Press::Stop(Stop::RecentFile(index)));
        let kind = t(koru_i18n::current(), Word::LchFile);
        let place = match recent.place.as_str() {
            "" => kind.to_owned(),
            folder => format!("{folder} \u{b7} {kind}"),
        };
        let spoken = format!("{}, {place}", recent.name);
        let content = build.row_in_sight().then(|| {
            let glyph = koru_ui::file_icon::FileIcon::new(None, Some(&recent.name)).glyph();
            self.row_content(
                Mark::Glyph(glyph),
                Words::plain(recent.name),
                Some(Excerpt {
                    lead: Lead::None,
                    words: Words::plain(place),
                }),
                None,
                Words::default(),
                None,
            )
        });
        Row {
            key,
            spoken,
            selected: build.current == Some(Stop::RecentFile(index)),
            waiting: false,
            content,
        }
    }

    fn recent_row(&mut self, build: &mut Builder, index: usize, recent: ShownRecent) -> Row {
        let item = &recent.item;
        let id = format!(
            "{}/{}/{}",
            item.kind.token(),
            item.target_id,
            item.sub_id.as_deref().unwrap_or_default()
        );
        let key = build.key(&id, "recent");
        let key = build.press(key, Press::Stop(Stop::Recent(index)));
        let age = relative_age(item.opened_at_ms);
        let spoken = format!("{}, {}, {age}", recent.title, recent.place);
        let content = build.row_in_sight().then(|| {
            self.row_content(
                Mark::Glyph(recent.glyph),
                Words::plain(recent.title),
                Some(Excerpt {
                    lead: Lead::None,
                    words: Words::plain(recent.place),
                }),
                None,
                Words::plain(age),
                None,
            )
        });
        Row {
            key,
            spoken,
            selected: build.current == Some(Stop::Recent(index)),
            waiting: false,
            content,
        }
    }

    /// Something is typed: what was found, then what can be made from it.
    fn answer_sections(&mut self, build: &mut Builder) -> Vec<Section> {
        let mut sections = Vec::new();
        let hits = self.page.hits.len();
        let found = hits + self.leading.len() + self.trailing.len();
        if found > 0 {
            sections.push(heading("results", Word::LchResults));
            build.y += 28.0;
            let leading = self.leading.clone();
            let trailing = self.trailing.clone();
            let mut rows = Vec::with_capacity(found);
            for (at, offered) in leading.into_iter().enumerate() {
                rows.push(self.offered_row(build, offered, Stop::Leading(at)));
            }
            rows.extend((0..hits).map(|index| self.hit_row(build, index)));
            for (at, offered) in trailing.into_iter().enumerate() {
                rows.push(self.offered_row(build, offered, Stop::Trailing(at)));
            }
            sections.push(Section::Rows(rows));
        } else if self.unavailable.is_none() && self.directory_hits().is_empty() {
            let (message, links) = self.verdict(build);
            sections.push(message);
            build.y += 64.0;
            if !links.is_empty() {
                build.y += links.len() as f32 * 30.0;
                sections.push(Section::Links(links));
            }
        }
        if self.directory_shown() {
            self.folder_sections(build, &mut sections);
        }
        let create = self.create_rows();
        if !create.is_empty() {
            // Under the verdict's own words the rows need no second heading.
            if found > 0 || !self.empty_page_is_verdict() || self.unavailable.is_some() {
                sections.push(heading("create", Word::LchCreate));
                build.y += 34.0;
            }
            sections.push(Section::Rows(
                create
                    .into_iter()
                    .enumerate()
                    .map(|(index, row)| self.create_row(build, index, row))
                    .collect(),
            ));
        }
        sections
    }

    /// **The workspace's folders on disk**, under what the Store found: a
    /// heading with *Refresh index* at its end, the reason when there is
    /// nothing to list, and the matches.
    fn folder_sections(&mut self, build: &mut Builder, sections: &mut Vec<Section>) {
        let refresh = self.directory_refreshable().then(|| HeadingAction {
            key: build.press(
                ElKey::surface(elements::SURFACE, "refresh-folders"),
                Press::RefreshFolders,
            ),
            words: Word::DirectorySearchRefresh,
            spoken: Word::DirectorySearchRefresh,
        });
        sections.push(Section::Heading(Heading {
            part: "folders",
            words: Word::DirectorySearchTitle,
            action: refresh,
            hint: None,
        }));
        build.y += 34.0;
        let status = self.directory_status();
        if !status.is_empty() {
            sections.push(Section::Note(status));
            build.y += 28.0;
        }
        let hits = self.directory_hits().to_vec();
        if hits.is_empty() {
            return;
        }
        let rows = hits
            .iter()
            .enumerate()
            .map(|(index, hit)| self.folder_row(build, index, hit))
            .collect();
        sections.push(Section::Rows(rows));
    }

    fn folder_row(
        &mut self,
        build: &mut Builder,
        index: usize,
        hit: &koru_api_client::directory_roots::DirectorySearchHit,
    ) -> Row {
        let (name, place) = Self::directory_row_words(hit);
        let key = build.key(&format!("{:?}", hit.target), "folder-match");
        let key = build.press(key, Press::Stop(Stop::Folder(index)));
        let spoken = match hit.snippet.as_str() {
            "" => format!("{name}, {place}"),
            snippet => format!("{name}, {place}, {snippet}"),
        };
        let content = build.row_in_sight().then(|| {
            let excerpt = (!hit.snippet.is_empty()).then(|| Excerpt {
                lead: Lead::None,
                words: Words::plain(hit.snippet.clone()),
            });
            self.row_content(
                Mark::Glyph(Self::directory_glyph(hit)),
                Words::plain(name),
                excerpt,
                None,
                Words::plain(place),
                None,
            )
        });
        Row {
            key,
            spoken,
            selected: build.current == Some(Stop::Folder(index)),
            waiting: self.directory.replacing,
            content,
        }
    }

    /// Why the list is empty, and where else there is to look. Only the last
    /// of these is a verdict: while something in scope is still being indexed
    /// or read, nothing found is a progress report.
    fn verdict(&self, build: &mut Builder) -> (Section, Vec<Link>) {
        let lang = koru_i18n::current();
        let say = |title: String, detail: Option<String>| Section::Message { title, detail };
        if self.first_answer_pending() {
            return (
                say(t(lang, Word::LchSearching).to_owned(), None),
                Vec::new(),
            );
        }
        if let Some(heading) = self.indexing_heading() {
            let detail = t(lang, Word::LchIndexingDetail).to_owned();
            return (say(heading, Some(detail)), Vec::new());
        }
        if let Some((heading, detail)) = self.reading_heading() {
            return (say(heading, Some(detail)), Vec::new());
        }
        if self.filters.active() {
            return (
                say(
                    t(lang, Word::LchAllFiltered).to_owned(),
                    Some(t(lang, Word::LchTurnOneBackOn).to_owned()),
                ),
                Vec::new(),
            );
        }
        if self.lifecycle != LifecycleFilter::Live {
            return (
                say(t(lang, Word::LchNoneDeleted).to_owned(), None),
                Vec::new(),
            );
        }
        // The words that were looked for, which may be a letter behind.
        let typed = match &self.answered {
            Some(answered) if self.replacing_results() => answered.words.as_str(),
            _ => self.query.raw_text().trim(),
        };
        let title = if self.archived_only {
            t(lang, Word::LchNoneArchived).to_owned()
        } else if self.create_shown() {
            fill(t(lang, Word::LchNothingFoundStart), &[typed])
        } else {
            fill(t(lang, Word::LchNothingFound), &[typed])
        };
        let scoped = matches!(self.scope, SearchScope::Workspace { .. });
        let archived = self.has_archived_workspaces();
        // **Search looks in the workspace you are in.** When that finds
        // nothing, say how to look further, with the key.
        let detail = match koru_keys::show_hint(
            koru_keys::Hinted::Literal("Ctrl+Space"),
            koru_keys::Section::Tooltip,
        ) {
            Some(chord) if scoped => fill(t(lang, Word::LchWidenHint), &[&chord]),
            _ if archived => t(lang, Word::LchMaybeArchived).to_owned(),
            _ => t(lang, Word::LchMaybeDeleted).to_owned(),
        };
        let mut links = Vec::new();
        let mut offer = |part: &'static str, words: Word, place: Elsewhere| {
            let key = ElKey::surface(elements::SURFACE, part);
            links.push(Link {
                key: build.press(key, Press::Elsewhere(place)),
                words,
                glyph: None,
            });
        };
        if scoped {
            offer("all", Word::LchSearchAll, Elsewhere::AllWorkspaces);
        }
        if archived {
            offer("archived", Word::LchSearchArchived, Elsewhere::Archived);
        }
        offer("deleted", Word::LchSearchDeleted, Elsewhere::Deleted);
        (say(title, Some(detail)), links)
    }

    /// Whether the profile has archived workspaces this search has not looked
    /// in.
    fn has_archived_workspaces(&self) -> bool {
        matches!(&self.scope, SearchScope::Global)
            && !self.archived_only
            && self
                .selected_profile
                .is_some_and(|profile| !self.catalog.archived_workspaces_of(profile).is_empty())
    }

    /// A row's content, its words given the room the surface has.
    fn row_content(
        &mut self,
        mark: Mark,
        title: Words,
        excerpt: Option<Excerpt>,
        due: Option<String>,
        place: Words,
        chord: Option<KeyChipLeaf>,
    ) -> RowContent {
        // The date's chip: its icon, its insets and the gaps round them.
        let due_w = due.as_ref().map_or(0.0, |due| {
            Words::plain(due.clone()).width(&mut self.engine, theme::roles::META) + 44.0
        });
        let chord_w = chord.as_ref().map_or(0.0, |chord| chord.width() + 10.0);
        // The row's insets, the mark, and the gap after it.
        let room = (self.list_width() - 20.0 - 26.0 - due_w - chord_w).max(1.0);
        let place_w = if place.text.is_empty() {
            0.0
        } else {
            place
                .width(&mut self.engine, theme::roles::META)
                .min(room * 0.36)
        };
        // A gap either side of whatever stands between the title and the place.
        let left = (room - place_w - 20.0).max(1.0);
        let most = if excerpt.is_some() { left * 0.6 } else { left };
        let title_w = title
            .width(&mut self.engine, theme::roles::ROW)
            .min(most)
            .max(1.0);
        RowContent {
            mark,
            title,
            title_w,
            excerpt,
            due,
            place,
            place_w,
            chord,
        }
    }

    fn hit_row(&mut self, build: &mut Builder, index: usize) -> Row {
        let lang = koru_i18n::current();
        let hit = self.page.hits[index].clone();
        let key = build.key(&hit_key(&hit), "result");
        let key = build.press(key, Press::Stop(Stop::Hit(index)));
        let title_match = Self::is_title_match(&hit);
        let content = build.row_in_sight().then(|| {
            let spans = |spans: &[koru_store_wire::search::MatchSpan]| {
                spans
                    .iter()
                    .map(|span| Span {
                        start: span.start,
                        end: span.end,
                    })
                    .collect::<Vec<_>>()
            };
            let (title, excerpt) = if title_match {
                let marked = valid_spans(&hit.snippet, spans(&hit.spans));
                (
                    Words {
                        text: hit.snippet.clone(),
                        spans: marked,
                    },
                    None,
                )
            } else {
                (Words::plain(hit.title.clone()), Some(excerpt_of(&hit)))
            };
            let (mut place, mut marked) = row_text::place(&hit);
            if self.sort == SearchSort::ObservedModified
                && let Some(modified) = hit.observed_modified_at_ms
            {
                let age = format!("{}{}", relative_age(modified), row_text::SEPARATOR);
                for span in &mut marked {
                    span.start += age.len();
                    span.end += age.len();
                }
                place = format!("{age}{place}")
                    .trim_end_matches(row_text::SEPARATOR)
                    .to_owned();
            }
            let place = Words {
                spans: valid_spans(&place, marked),
                text: place,
            };
            let mark = self.hit_mark(&hit);
            self.row_content(mark, title, excerpt, None, place, None)
        });
        Row {
            key,
            spoken: row_text::spoken(lang, &hit, title_match),
            selected: build.current == Some(Stop::Hit(index)),
            waiting: self.replacing_results(),
            content,
        }
    }

    /// What stands before a result: a list's color, a Bot's face, the glyph of
    /// what it is.
    fn hit_mark(&self, hit: &SearchHit) -> Mark {
        if let Some(list) = &hit.list {
            return Mark::Swatch(
                list.color
                    .as_deref()
                    .and_then(theme::accent_tone)
                    .map(|tone| tone.swatch),
            );
        }
        Mark::Glyph(if self.ai_targets.contains_key(&hit_key(hit)) {
            icons::CHAT_CIRCLE
        } else if hit.task.is_some() {
            // A task wears the Tasks icon, so it reads as a task before a word
            // of it is read.
            icons::CHECK_SQUARE_OFFSET
        } else if hit.kind == "workspace" {
            icons::FOLDER
        } else if hit.document_kind == "file" {
            koru_ui::file_icon::FileIcon::new(hit.mime.as_deref(), Some(&hit.title)).glyph()
        } else if hit.document_kind == "canvas" {
            icons::CANVAS
        } else {
            icons::DOCUMENT
        })
    }

    fn recent_query_row(&mut self, build: &mut Builder, index: usize) -> Row {
        let text = self.recent_queries[index].text.clone();
        let key = build.key(&text, "recent-search");
        let key = build.press(key, Press::Stop(Stop::RecentQuery(index)));
        let content = build.row_in_sight().then(|| {
            self.row_content(
                Mark::Glyph(icons::CLOCK),
                Words::plain(text.clone()),
                None,
                None,
                Words::default(),
                None,
            )
        });
        Row {
            key,
            spoken: text,
            selected: build.current == Some(Stop::RecentQuery(index)),
            waiting: false,
            content,
        }
    }

    /// A row of the host's, or a command: its name with the typed words marked,
    /// and what it is at the end.
    fn offered_row(&mut self, build: &mut Builder, offered: Offered, stop: Stop) -> Row {
        let lang = koru_i18n::current();
        let (id, mark, name, detail) = match offered {
            Offered::Place(place) => (
                place.id,
                match place.face {
                    Some(face) => Mark::Face(face, place.name.clone()),
                    None => Mark::Glyph(place.glyph),
                },
                place.name,
                place.detail,
            ),
            Offered::Command(command) => (
                command.part().to_owned(),
                Mark::Glyph(command.glyph()),
                t(lang, command.name()).to_owned(),
                t(lang, Word::LchCommand).to_owned(),
            ),
        };
        let key = build.key(&id, "offered");
        let key = build.press(key, Press::Stop(stop));
        let spoken = match detail.as_str() {
            "" => name.clone(),
            detail => format!("{name}, {detail}"),
        };
        let content = build.row_in_sight().then(|| {
            let marked = place_spans(&name, self.query.raw_text().trim()).unwrap_or_default();
            let title = Words {
                spans: valid_spans(
                    &name,
                    marked.into_iter().map(|span| Span {
                        start: span.start,
                        end: span.end,
                    }),
                ),
                text: name,
            };
            self.row_content(mark, title, None, None, Words::plain(detail), None)
        });
        Row {
            key,
            spoken,
            selected: build.current == Some(stop),
            waiting: false,
            content,
        }
    }

    fn create_row(&mut self, build: &mut Builder, index: usize, row: start::CreateRow) -> Row {
        let key = build.press(
            ElKey::surface(elements::SURFACE, row.part),
            Press::Stop(Stop::Create(index)),
        );
        let spoken = [
            Some(row.title.as_str()),
            row.due.as_deref(),
            Some(row.place.as_str()),
        ]
        .into_iter()
        .flatten()
        .filter(|words| !words.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
        let content = build.row_in_sight().then(|| {
            let chord = self.tile_chord(row.item);
            let chord = self.chord_chip(chord);
            self.row_content(
                Mark::Glyph(row.item.glyph()),
                Words::plain(row.title),
                None,
                row.due,
                Words::plain(row.place),
                chord,
            )
        });
        Row {
            key,
            spoken,
            selected: build.current == Some(Stop::Create(index)),
            waiting: false,
            content,
        }
    }

    /// What stands before the words while something pasted is held.
    fn pasted_chip(&mut self, build: &mut Builder) -> Option<Chip> {
        const NAME_MAX: f32 = 200.0;
        let pasted = self.pasted.clone()?;
        let name = pasted.name();
        build.press(elements::REMOVE_KEY, Press::RemovePasted);
        Some(Chip {
            glyph: pasted.glyph(),
            shown: self
                .engine
                .elided(&name, theme::role::meta(), NAME_MAX)
                .to_string(),
            name,
        })
    }

    /// What a pasted thing can become.
    fn pasted_sections(&mut self, build: &mut Builder) -> Vec<Section> {
        let Some(pasted) = self.pasted.clone() else {
            return Vec::new();
        };
        let mut sections = vec![heading("pasted", pasted.heading())];
        let rows = self.pasted_rows();
        sections.push(Section::Rows(
            rows.into_iter()
                .map(|row| self.pasted_row(build, &pasted, row))
                .collect(),
        ));
        if matches!(*pasted, Pasted::Files(_)) {
            sections.push(Section::Note(
                t(koru_i18n::current(), Word::LchStoredFilesNote).to_owned(),
            ));
        }
        sections
    }

    fn pasted_row(&mut self, build: &mut Builder, pasted: &Pasted, row: PastedRow) -> Row {
        let lang = koru_i18n::current();
        let stop = Stop::Pasted(row);
        let key = build.press(
            ElKey::surface(elements::SURFACE, row.part()),
            Press::Stop(stop),
        );
        // What it will be called, where that says more than the chip does.
        let named = !self.note().is_empty() || matches!(pasted, Pasted::Text(_));
        let (called, due) = match self.pasted_use(row) {
            PastedUse::Document { title } if named => (title, None),
            PastedUse::Task { title, due } if named => (title, due),
            _ => (String::new(), None),
        };
        let due = due.map(|due| start::due_words(due, (self.clock)()));
        let place = match row {
            PastedRow::Task => self.tile_default(NewItem::Task),
            PastedRow::Files => match self.home_name() {
                Some(name) => fill(t(lang, Word::LchFilesOf), &[&name]),
                None => String::new(),
            },
            PastedRow::Chat | PastedRow::Document => String::new(),
        };
        let title = t(lang, pasted.words(row));
        let spoken = [title, &called, due.as_deref().unwrap_or_default(), &place]
            .into_iter()
            .filter(|words| !words.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let chord = koru_keys::show_hint(row.shortcut(), koru_keys::Section::Menu);
        let chord = self.chord_chip(chord);
        let called = (!called.is_empty()).then(|| Excerpt {
            lead: Lead::None,
            words: Words::plain(called),
        });
        let content = self.row_content(
            Mark::Glyph(row.glyph()),
            Words::plain(title),
            called,
            due,
            Words::plain(place),
            chord,
        );
        Row {
            key,
            spoken,
            selected: build.current == Some(stop),
            waiting: false,
            content: Some(content),
        }
    }

    /// The workspace new things go to, by name.
    fn home_name(&self) -> Option<String> {
        match &self.scope {
            SearchScope::Workspace { name, .. } => Some(name.clone()),
            SearchScope::Global => {
                let (_, workspace) = self.destination()?;
                self.workspace_name(workspace)
            }
        }
    }

    fn pins(&mut self, build: &mut Builder) -> Vec<Pin> {
        const TITLE_MAX: f32 = 140.0;
        let pins = self.pinned.clone();
        pins.iter()
            .enumerate()
            .map(|(index, (title, document, _, show))| {
                let key = build.key(&document.to_storage(), "pin");
                let (emoji, label) = pin_parts(title);
                let label = (*show && !label.is_empty()).then(|| {
                    self.engine
                        .elided(label, theme::role::meta(), TITLE_MAX)
                        .to_string()
                });
                Pin {
                    key: build.press(key, Press::Stop(Stop::Pin(index))),
                    mark: emoji.map_or(Mark::Glyph(icons::DOCUMENT), |emoji| {
                        Mark::Emoji(emoji.to_owned())
                    }),
                    label,
                    spoken: title.clone(),
                    selected: build.current == Some(Stop::Pin(index)),
                }
            })
            .collect()
    }

    fn offer_spec(&mut self, build: &mut Builder) -> Option<OfferSpec> {
        const PARTS: [&str; 4] = ["offer-1", "offer-2", "offer-3", "offer-4"];
        let view = self.offer_view()?;
        let lang = koru_i18n::current();
        let buttons = view
            .actions
            .iter()
            .zip(PARTS)
            .enumerate()
            .map(|(index, (action, part))| {
                let label = action.label(lang);
                let style = offer_style(*action);
                let key = ElKey::surface(elements::SURFACE, part);
                OfferButton {
                    key: build.press(key, Press::Offer(index)),
                    label,
                    style,
                    width: koru_ui::ActionButton::new(label, style, None).width(&mut self.engine),
                }
            })
            .collect();
        Some(OfferSpec {
            words: elements::leaves::OfferWords {
                sentence: view.sentence,
                fraction: view.fraction,
            },
            buttons,
        })
    }

    /// **The footer says where the search is looking.** Its words do not change
    /// with each keystroke; a wait is named only once it is long enough to be
    /// one.
    fn footer_spec(&mut self) -> Footer {
        const SCOPE_MAX: f32 = 150.0;
        let lang = koru_i18n::current();
        let (scope, glyph) = match &self.scope {
            SearchScope::Workspace { name, .. } => {
                (fill(t(lang, Word::LchSearchingIn), &[name]), icons::FOLDER)
            }
            SearchScope::Global => {
                let total = self.workspace_facets().count();
                let excluded = self.excluded_workspace_ids();
                let on = self
                    .workspace_facets()
                    .filter(|facet| {
                        WorkspaceId::parse(&facet.workspace)
                            .is_none_or(|id| !excluded.contains(&id))
                    })
                    .count();
                let words = if on == total {
                    t(lang, Word::LchAllWorkspaces).to_owned()
                } else {
                    fill(
                        t(lang, Word::LchWorkspacesOf),
                        &[&on.to_string(), &total.to_string()],
                    )
                };
                (words, icons::GLOBE)
            }
        };
        let hint = if self.searching_for_long() {
            Some(t(lang, Word::LchSearching).to_owned())
        } else {
            self.key_hint()
        };
        Footer {
            scope: self
                .engine
                .elided(&scope, theme::role::meta(), SCOPE_MAX)
                .to_string(),
            scope_spoken: scope,
            scope_glyph: glyph,
            scope_menu: matches!(self.scope, SearchScope::Global) && self.scope_home.is_none(),
            destination: self.destination_spec(),
            narrowed: self.filters.active(),
            open: self.menu == SearchMenu::Workspaces,
            reset: self.filters_resettable(),
            widen: self.offers_wider_search(hint.as_deref()),
            hint,
        }
    }

    /// The workspace new things go to, where there is a choice to make.
    fn destination_spec(&mut self) -> Option<Destination> {
        const NAME_MAX: f32 = 120.0;
        let (_, workspace) = self.destination()?;
        let entry = self.catalog.entry(workspace)?;
        let (name, icon, color) = (entry.name.clone(), entry.icon.clone(), entry.color.clone());
        Some(Destination {
            shown: self
                .engine
                .elided(&name, theme::role::meta(), NAME_MAX)
                .to_string(),
            open: self.menu == SearchMenu::Destinations,
            icon,
            color,
            name,
        })
    }

    /// Whether the footer spells out the way to every workspace: in the app,
    /// beside what the keys do, while both have room.
    fn offers_wider_search(&mut self, hint: Option<&str>) -> bool {
        if !self.in_app()
            || self.query.is_empty()
            || !matches!(self.scope, SearchScope::Workspace { .. })
            || self.filters_resettable()
        {
            return false;
        }
        let words = t(koru_i18n::current(), Word::LchSearchAll);
        let mut width =
            |words: &str, role| Words::plain(words.to_owned()).width(&mut self.engine, role);
        let taken = width(words, theme::roles::META)
            + hint.map_or(0.0, |hint| width(hint, theme::roles::HINT));
        // The scope at its widest, and the insets round the three.
        taken + 250.0 <= self.viewport.0
    }

    /// What the keys do to the row they are on, while they are on one. The
    /// last search offered again says first how it is replaced.
    fn key_hint(&self) -> Option<String> {
        if self.pasted.is_some() {
            return Some(fill(
                t(koru_i18n::current(), Word::LchPastedHint),
                &[&tooltip_chord("↵")?, &tooltip_chord("Esc")?],
            ));
        }
        if self.query.is_empty() && !self.not_sent.is_empty() {
            return Some(fill(
                t(koru_i18n::current(), Word::LchEscKeepsNotSent),
                &[&tooltip_chord("Esc")?],
            ));
        }
        if self.query.is_empty() || self.current_stop().is_none() {
            return None;
        }
        let lang = koru_i18n::current();
        let key = tooltip_chord;
        if self.remembered {
            return Some(fill(t(lang, Word::LchReopenHint), &[&key("Esc")?]));
        }
        let (open, window) = (key("↵")?, key("Ctrl+↵")?);
        Some(if self.in_app() {
            let split = key("Shift+↵")?;
            fill(t(lang, Word::LchFooterApp), &[&open, &split, &window])
        } else {
            fill(t(lang, Word::LchFooterGlobal), &[&open, &window])
        })
    }

    pub(crate) fn searching_for_long(&self) -> bool {
        self.replacing_results()
            && self
                .replacing_since
                .is_some_and(|since| since.elapsed() >= SAY_SEARCHING_AFTER)
    }
}

/// A chord as it is written in a sentence, or on a chip; `None` while hints
/// are turned off there.
fn tooltip_chord(chord: &'static str) -> Option<String> {
    koru_keys::show_hint(
        koru_keys::Hinted::Literal(chord),
        koru_keys::Section::Tooltip,
    )
}

fn menu_chord(chord: &'static str) -> Option<String> {
    koru_keys::show_hint(koru_keys::Hinted::Literal(chord), koru_keys::Section::Menu)
}

fn heading(part: &'static str, words: Word) -> Section {
    Section::Heading(Heading {
        part,
        words,
        action: None,
        hint: None,
    })
}

/// A match inside: its words as the Store cut them, and what they were read
/// from.
pub(crate) fn excerpt_of(hit: &SearchHit) -> Excerpt {
    let lead = if row_text::is_picture(hit) {
        Lead::Picture(row_text::picture_name(hit).map(str::to_owned))
    } else {
        row_text::page_label(koru_i18n::current(), hit).map_or(Lead::None, Lead::Page)
    };
    Excerpt {
        lead,
        words: Words {
            spans: valid_spans(
                &hit.snippet,
                hit.spans.iter().map(|span| Span {
                    start: span.start,
                    end: span.end,
                }),
            ),
            text: hit.snippet.clone(),
        },
    }
}
