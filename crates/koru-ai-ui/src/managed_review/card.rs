// SPDX-License-Identifier: MPL-2.0
//! The review card under the pointer and the keyboard: hover and tooltips
//! from what was drawn, the result's words selectable as a chat reply's are
//! (a drag, a double click, `Ctrl+C`, `Ctrl+L`), and the reply actions a
//! chat reply has — copy the whole result, save it as a document.
use super::*;
use koru_draw::el::Key as Control;
use parley::editing::Selection;

impl ChatSurface {
    fn pill_key(&self, part: Part) -> Control {
        Control::model(
            self.review.pill_token.as_u128() ^ u128::from(part.code()),
            "queue-pill",
        )
    }

    /// This pill lives beside the transcript. Its measured controls join
    /// the transcript anchors without hiding other work actions.
    pub(crate) fn pill_controls(&self) -> Vec<BotWorkControl> {
        if self.queue_bot().is_none() || self.review.pill.is_none() || self.review.open {
            return Vec::new();
        }
        if let Some(p) = self.queue_menu() {
            return self
                .review
                .targets
                .iter()
                .filter_map(|&(part, bounds, enabled)| {
                    if !enabled {
                        return None;
                    }
                    let name = match part {
                        Part::Show(0) => format!(
                            "{} · {}",
                            t(self.lang, Words::QueueAll),
                            self.number(p.count)
                        ),
                        Part::Show(i) => {
                            let share = p.routines.get(i as usize - 1)?;
                            format!(
                                "{} · {}",
                                share.name,
                                self.number(share.questions + share.results)
                            )
                        }
                        Part::ClearAll => koru_i18n::fill(
                            t(self.lang, Words::BotsReviewClearAll),
                            &[&self.number(p.results)],
                        ),
                        _ => return None,
                    };
                    Some(BotWorkControl {
                        key: self.pill_key(part),
                        bounds,
                        name,
                    })
                })
                .collect();
        }
        let Some(bounds) = self.composer_shell.as_ref().and_then(|s| s.review()) else {
            return Vec::new();
        };
        let Some(n) = self.review_label() else {
            return Vec::new();
        };
        vec![BotWorkControl {
            key: self.pill_key(Part::Count),
            bounds,
            name: format!("{} · {}", t(self.lang, Words::AssignmentNeedsYou), n),
        }]
    }

    pub(crate) fn pill_focus_key(&self) -> Option<Control> {
        (self.focus == Focus::RoutineReview && self.review.pill.is_some() && !self.review.open)
            .then(|| {
                self.pill_key(if self.queue_menu().is_some() {
                    self.review.cursor
                } else {
                    Part::Count
                })
            })
    }

    pub(crate) fn pill_access(&mut self, key: Control, activate: bool) -> bool {
        if key.part != "queue-pill" || !self.pill_controls().iter().any(|c| c.key == key) {
            return false;
        }
        self.focus = Focus::RoutineReview;
        if self.queue_menu().is_some() {
            let Some(part) = self
                .menu_parts()
                .into_iter()
                .find(|p| self.pill_key(*p) == key)
            else {
                return false;
            };
            self.review.cursor = part;
            return !activate || self.review_action(part);
        }
        !activate || self.pill_request()
    }

    fn attention_key(&self, part: Part) -> Control {
        // The same choice index in a replacement prompt is a different
        // action, even when the label and bounds happen to be identical.
        Control::model(
            self.review.token.as_u128() ^ u128::from(part.code()),
            part.name(),
        )
    }

    /// Native controls are projected from the same measured button targets
    /// the pointer uses. The composer remains a sibling and keeps input focus.
    pub fn attention_card_semantics(&self) -> Option<BotWorkSemantics> {
        if !self.review.open {
            return self.room_controls();
        }
        if !self.assignment_item() {
            return None;
        }
        let detail = self.review_displayed()?;
        let bounds = self.review.panel?;
        let actions = self.review_actions();
        let controls = self
            .review
            .targets
            .iter()
            .filter_map(|&(part, bounds, enabled)| {
                if !enabled
                    || bounds.w <= 0.
                    || bounds.h <= 0.
                    || self.review.menu != matches!(part, Part::Show(_))
                    || (self.review.answer.is_some() && part != Part::Close)
                {
                    return None;
                }
                let name = match part {
                    Part::Close => self.review_back_label().to_owned(),
                    Part::Previous => t(self.lang, Words::BotsReviewPrevious).into(),
                    Part::Next => t(self.lang, Words::BotsReviewNext).into(),
                    Part::Count => koru_i18n::fill(
                        t(self.lang, Words::AiFindCount),
                        &[
                            &self.number(self.review_position()? as u64 + 1),
                            &self.number(self.review_total()),
                        ],
                    ),
                    Part::Show(i) => {
                        review_item_title(self.lang, self.review.items.get(usize::from(i))?)
                    }
                    Part::Copy => t(self.lang, Words::AiReplyCopy).into(),
                    Part::Save => t(self.lang, Words::AiReplySave).into(),
                    _ => actions.iter().find(|a| a.0 == part)?.1.clone(),
                };
                Some(BotWorkControl {
                    key: self.attention_key(part),
                    bounds,
                    name,
                })
            })
            .collect();
        Some(BotWorkSemantics {
            bounds,
            name: format!(
                "{} · {}",
                t(self.lang, Words::AssignmentNeedsYou),
                review_item_title(self.lang, &detail.item)
            ),
            details: format!("{}\n{}", self.review_words().0, detail.text),
            focus: if self.focus == Focus::RoutineReview {
                self.attention_key(self.review.cursor)
            } else {
                Control::model(self.review.token.as_u128(), "review-composer")
            },
            controls,
        })
    }

    pub fn attention_card_revision(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        if !self.review.open {
            let Some(room) = self.room_controls() else {
                return 0;
            };
            let mut hash = std::collections::hash_map::DefaultHasher::new();
            room.focus.hash(&mut hash);
            room.name.hash(&mut hash);
            room.details.hash(&mut hash);
            for c in room.controls {
                c.key.hash(&mut hash);
                c.name.hash(&mut hash);
                [c.bounds.x, c.bounds.y, c.bounds.w, c.bounds.h]
                    .map(f32::to_bits)
                    .hash(&mut hash);
            }
            return hash.finish();
        }
        if !self.assignment_item() {
            return 0;
        }
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.review.token.hash(&mut hash);
        self.review.cursor.code().hash(&mut hash);
        (self.focus == Focus::RoutineReview).hash(&mut hash);
        self.review.menu.hash(&mut hash);
        self.review.count.hash(&mut hash);
        self.review.answer.hash(&mut hash);
        for &(part, bounds, enabled) in &self.review.targets {
            part.code().hash(&mut hash);
            enabled.hash(&mut hash);
            [bounds.x, bounds.y, bounds.w, bounds.h]
                .map(f32::to_bits)
                .hash(&mut hash);
        }
        hash.finish()
    }

    pub fn attention_card_focus(&mut self, target: Control) -> bool {
        if !self.review.open {
            return self.room_focus(target, false);
        }
        if !self
            .attention_card_semantics()
            .is_some_and(|s| s.controls.iter().any(|c| c.key == target))
        {
            return false;
        }
        let Some(part) = self
            .review
            .targets
            .iter()
            .find(|(part, _, _)| self.attention_key(*part) == target)
            .map(|t| t.0)
        else {
            return false;
        };
        self.review.cursor = part;
        self.focus = Focus::RoutineReview;
        true
    }

    pub fn attention_card_activate(&mut self, target: Control) -> bool {
        if !self.review.open {
            return self.room_focus(target, true);
        }
        if !self.attention_card_focus(target) {
            return false;
        }
        self.review_action(self.review.cursor)
    }
}

/// One block of the result, laid out as a chat reply's block is.
pub(crate) struct CardBlock {
    pub block: crate::layout_cache::BlockLayout,
    /// Where the block's text starts in [`WordsLayout::text`].
    pub start: usize,
    /// The block's top, from the words' top.
    pub top: f32,
}

impl CardBlock {
    /// Text a selection can land in: not a table, picture or rule.
    fn selectable(&self) -> bool {
        self.block.table.is_none() && self.block.image.is_none() && !self.block.text.is_empty()
    }
}

/// The result as last laid out, at the width it was laid out for.
/// **Drawn as the chat draws a reply** (2026-11-23): the same Markdown
/// blocks — headings, lists, emphasis, tables — not its raw source.
pub(crate) struct WordsLayout {
    pub source: String,
    pub width: f32,
    pub link_previews: bool,
    pub previews_seen: u64,
    /// The blocks' text, joined as their copy reads: what a selection
    /// indexes, in bytes.
    pub text: String,
    pub blocks: std::rc::Rc<Vec<CardBlock>>,
    pub height: f32,
}

/// The same formatted result as the chat card, for the Inbox reader.
/// Keep the last layout and text selection across repaints and scrolling.
#[derive(Default)]
pub struct ReviewBody {
    words: Option<WordsLayout>,
    result: Option<Uuid>,
    selection: Option<(usize, usize)>,
    dragging: bool,
    pill: crate::quote_pills::AddPill,
}

impl ReviewBody {
    pub fn run_facts(
        lang: koru_i18n::Lang,
        report: &koru_ai_core::bots::routines::RoutineRunReport,
    ) -> String {
        super::run_details::facts(lang, report)
    }

    pub fn element(
        &mut self,
        engine: &mut TextEngine,
        result: Uuid,
        source: &str,
        width: f32,
    ) -> koru_draw::el::El {
        let width = width.max(1.);
        if self.result != Some(result) || self.words.as_ref().is_some_and(|w| w.source != source) {
            self.clear();
            self.result = Some(result);
        }
        if self
            .words
            .as_ref()
            .is_none_or(|w| w.source != source || (w.width - width).abs() >= 0.5)
        {
            self.words = Some(WordsLayout::new(engine, source, width, None));
        }
        let words = self.words.as_ref().unwrap();
        super::controls::body(
            words.blocks.clone(),
            words.height,
            self.range(),
            Default::default(),
            false,
            Default::default(),
            false,
            None,
        )
    }

    pub const WORDS: &'static str = super::controls::WORDS;

    fn range(&self) -> Option<std::ops::Range<usize>> {
        let (a, b) = self.selection?;
        (a != b).then_some(a.min(b)..a.max(b))
    }

    pub fn selected(&self, result: Uuid) -> Option<&str> {
        (self.result == Some(result)).then_some(())?;
        self.words.as_ref()?.text.get(self.range()?)
    }

    pub fn clear(&mut self) -> bool {
        self.pill.hide();
        self.dragging = false;
        self.selection.take().is_some()
    }

    pub fn press(&mut self, rect: Rect, x: f32, y: f32, word: bool) -> bool {
        let Some(words) = &self.words else {
            return false;
        };
        let Some((a, b)) = words.hit_selection(rect, x, y, false, word) else {
            return false;
        };
        self.pill.hide();
        self.selection = Some((a, b));
        self.dragging = !word;
        true
    }

    pub fn drag(&mut self, rect: Rect, x: f32, y: f32) -> bool {
        if !self.dragging {
            return false;
        }
        if let Some((_, b)) = self
            .words
            .as_ref()
            .and_then(|w| w.hit_selection(rect, x, y, true, false))
            && let Some((_, focus)) = self.selection.as_mut()
        {
            *focus = b;
        }
        true
    }

    pub fn release(&mut self) -> bool {
        std::mem::take(&mut self.dragging)
    }

    pub fn pill_at(&self, x: f32, y: f32) -> bool {
        self.pill.rect().is_some_and(|r| r.contains(x, y))
    }

    pub fn paint_pill(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        lang: koru_i18n::Lang,
        rect: Rect,
        area: Rect,
    ) {
        self.pill.hide();
        if self.dragging {
            return;
        }
        if let Some(anchor) = self
            .range()
            .and_then(|range| self.words.as_ref()?.selection_anchor(rect, range.start))
            && anchor.2 > area.y
            && anchor.1 < area.y + area.h
        {
            self.pill.paint(canvas, root, engine, lang, anchor, area);
        }
    }
}

impl WordsLayout {
    fn hit_selection(
        &self,
        rect: Rect,
        x: f32,
        y: f32,
        nearest: bool,
        word: bool,
    ) -> Option<(usize, usize)> {
        if !nearest && !rect.contains(x, y) {
            return None;
        }
        let b = self.block_at(y - rect.y, nearest)?;
        let (dx, dy) = b.block.text_offset();
        let (x, y) = (x - rect.x - dx, y - rect.y - b.top - dy);
        let selection = if word {
            Selection::word_from_point(&b.block.layout, x, y)
        } else {
            Selection::from_point(&b.block.layout, x, y)
        };
        let index = |byte: usize| b.start + byte.min(b.block.text.len());
        Some((
            index(selection.anchor().index()),
            index(selection.focus().index()),
        ))
    }

    fn selection_anchor(&self, rect: Rect, start: usize) -> Option<(f32, f32, f32)> {
        use parley::editing::Cursor;
        use parley::layout::Affinity;
        let b = self.block_of(start)?;
        let caret = Cursor::from_byte_index(&b.block.layout, start - b.start, Affinity::Downstream)
            .geometry(&b.block.layout, 1.);
        let (dx, dy) = b.block.text_offset();
        Some((
            rect.x + dx + caret.x0 as f32,
            rect.y + b.top + dy + caret.y0 as f32,
            rect.y + b.top + dy + caret.y1 as f32,
        ))
    }
    fn new(
        engine: &mut TextEngine,
        source: &str,
        width: f32,
        previews: Option<&std::collections::HashMap<String, crate::ImageLoad>>,
    ) -> Self {
        let link_previews = previews.is_some();
        let previews_seen = crate::link_preview::generation();
        let mut text = String::new();
        let mut top = 0.0;
        let mut blocks: Vec<CardBlock> = Vec::new();
        for block in koru_ai_core::finalize_markdown(MessageId::from_uuid(Uuid::nil()), source) {
            if let Some(previous) = blocks.last() {
                top += previous.block.gap_after();
            }
            let markdown = if let Some(images) = previews {
                crate::link_preview::for_display(&block.markdown, images)
            } else {
                std::borrow::Cow::Borrowed(block.markdown.as_str())
            };
            let block = crate::render_chat_block(engine, block.id, markdown.as_ref(), width);
            let card = CardBlock {
                start: 0,
                top,
                block,
            };
            top += card.block.height();
            let card = if card.selectable() {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                let start = text.len();
                text.push_str(&card.block.text);
                CardBlock { start, ..card }
            } else {
                CardBlock {
                    start: text.len(),
                    ..card
                }
            };
            blocks.push(card);
        }
        Self {
            source: source.to_owned(),
            width,
            link_previews,
            previews_seen,
            text,
            blocks: std::rc::Rc::new(blocks),
            height: top,
        }
    }

    /// The text block at `y` from the words' top — the one under it, or
    /// while dragging (`nearest`), the last one starting above it.
    fn block_at(&self, y: f32, nearest: bool) -> Option<&CardBlock> {
        let mut text = self.blocks.iter().filter(|block| block.selectable());
        if !nearest {
            return text.find(|b| y >= b.top && y < b.top + b.block.height());
        }
        let first = self.blocks.iter().find(|block| block.selectable());
        text.filter(|b| b.top <= y).last().or(first)
    }

    /// The block holding byte `index` of [`Self::text`].
    fn block_of(&self, index: usize) -> Option<&CardBlock> {
        self.blocks
            .iter()
            .filter(|block| block.selectable() && block.start <= index)
            .last()
    }
}

impl ChatSurface {
    /// What the card shows: the selected result, or — while the next one
    /// loads after a skip or an arrow — the one it showed last, so the card
    /// changes its content in place instead of emptying and growing back.
    pub(crate) fn review_displayed(&self) -> Option<&wire::ReviewDetail> {
        self.review.selected.as_ref().or(self.review.shown.as_ref())
    }

    pub(crate) fn review_words_stale(&self, generation: u64) -> bool {
        self.review.open
            && self
                .review
                .words
                .as_ref()
                .is_some_and(|words| words.previews_seen != generation)
    }

    pub(crate) fn invalidate_review_words(&mut self) {
        self.review.words = None;
    }

    /// The result laid out at `width`, reused while neither changes.
    pub(super) fn review_words_layout(
        &mut self,
        source: &str,
        width: f32,
    ) -> (std::rc::Rc<Vec<CardBlock>>, f32) {
        let generation = crate::link_preview::generation();
        let fresh = self.review.words.as_ref().is_some_and(|words| {
            words.source == source
                && (words.width - width).abs() < 0.5
                && words.link_previews == self.link_previews
                && (!self.link_previews || words.previews_seen == generation)
        });
        if !fresh {
            self.review.words = Some(WordsLayout::new(
                &mut self.engine,
                source,
                width,
                self.link_previews.then_some(&self.images),
            ));
            let blocks = self.review.words.as_ref().unwrap().blocks.clone();
            self.ensure_block_link_icons(blocks.iter().map(|card| &card.block));
        }
        let words = self.review.words.as_ref().unwrap();
        (words.blocks.clone(), words.height)
    }

    /// The byte of the words under `(x, y)`, when the point is on them and
    /// inside the card's visible body — or, while dragging (`nearest`), the
    /// nearest place in them.
    fn review_text_index(&self, x: f32, y: f32, nearest: bool) -> Option<usize> {
        let at = self.review.words_at?;
        let body = self.review.body?;
        if !nearest && (!at.contains(x, y) || !body.contains(x, y)) {
            return None;
        }
        let words = self.review.words.as_ref()?;
        words
            .hit_selection(at, x, y, nearest, false)
            .map(|(_, b)| b)
    }

    pub(super) fn review_selection_range(&self) -> Option<std::ops::Range<usize>> {
        let (anchor, focus) = self.review.selection?;
        let len = self.review.words.as_ref()?.text.len();
        let range = anchor.min(focus).min(len)..anchor.max(focus).min(len);
        (!range.is_empty()).then_some(range)
    }

    /// The selected part of the result's words.
    pub(crate) fn review_selected_text(&self) -> Option<String> {
        let range = self.review_selection_range()?;
        let words = self.review.words.as_ref()?;
        words
            .text
            .get(range)
            .filter(|piece| !piece.is_empty())
            .map(str::to_owned)
    }

    pub(crate) fn clear_review_selection(&mut self) -> bool {
        self.review.selecting = false;
        let had = self.review.selection.take().is_some();
        // The pill offered for these words goes with them.
        if had && self.selected_response_text().is_none() {
            self.add_pill.hide();
        }
        had
    }

    /// Where the selection starts, on screen: its first line's top and
    /// bottom and its first character's left edge, for the *Add to chat*
    /// pill over it.
    pub(crate) fn review_selection_start(&self) -> Option<(f32, f32, f32)> {
        let range = self.review_selection_range()?;
        let words = self.review.words.as_ref()?;
        let at = self.review.words_at?;
        let anchor = words.selection_anchor(at, range.start)?;
        // A first line scrolled out of the card's body offers nothing.
        if !self
            .review
            .body
            .is_some_and(|body| anchor.2 > body.y && anchor.1 < body.y + body.h)
        {
            return None;
        }
        Some(anchor)
    }

    /// **The link in the result's words under `(x, y)`** with its line box,
    /// for hover underline and the OpenGraph link card — asked through the
    /// same [`BlockLayout::link_at`] a chat reply's links are.
    ///
    /// [`BlockLayout::link_at`]: crate::layout_cache::BlockLayout::link_at
    pub(crate) fn review_conversation_link_at(
        &self,
        x: f32,
        y: f32,
    ) -> Option<crate::link_card::ConversationLink> {
        if !self.review.open
            || self
                .review_menu_at()
                .is_some_and(|menu| menu.contains(x, y))
        {
            return None;
        }
        let at = self.review.words_at?;
        let body = self.review.body?;
        if !at.contains(x, y) || !body.contains(x, y) {
            return None;
        }
        let words = self.review.words.as_ref()?;
        let local = y - at.y;
        let block = words
            .blocks
            .iter()
            .find(|block| local >= block.top && local < block.top + block.block.height())?;
        let origin = (at.x, at.y + block.top);
        let hit = block.block.link_at(x - origin.0, y - origin.1)?;
        Some(crate::link_card::ConversationLink::from_hit(
            &hit,
            origin,
            (x, y),
        ))
    }

    /// **The link in the result's words under `(x, y)`**, on the card's
    /// visible body: asked through the same [`BlockLayout::link_at`] a chat
    /// reply's links are.
    ///
    /// [`BlockLayout::link_at`]: crate::layout_cache::BlockLayout::link_at
    pub(crate) fn review_link_at(&self, x: f32, y: f32) -> Option<String> {
        self.review_conversation_link_at(x, y).map(|link| link.url)
    }

    /// A press in the result's words starts a selection there.
    /// **The card's cursor** where it covers the pointer (Steven,
    /// 2026-11-27: "hover on ok shows the text cursor. same goes for the
    /// dropdown chevron"): the I-beam in its words, the arrow on all the
    /// rest — never the I-beam of the reply it lies over.
    pub(crate) fn review_cursor(&self, x: f32, y: f32) -> Option<winit::window::CursorIcon> {
        use winit::window::CursorIcon;
        if !self.review_covers(x, y) {
            return None;
        }
        let on_target = self
            .review
            .targets
            .iter()
            .any(|(_, at, _)| at.contains(x, y));
        Some(
            if !on_target && self.review_text_index(x, y, false).is_some() {
                CursorIcon::Text
            } else {
                CursorIcon::Default
            },
        )
    }

    pub(super) fn review_text_press(&mut self, x: f32, y: f32) -> bool {
        let Some(index) = self.review_text_index(x, y, false) else {
            return false;
        };
        self.review.selection = Some((index, index));
        self.review.selecting = true;
        true
    }

    /// A double click in the result's words selects the word under it.
    pub(crate) fn review_double_click(&mut self, x: f32, y: f32) -> Option<bool> {
        if !self.review.open {
            return None;
        }
        let at = self.review.words_at?;
        self.review_text_index(x, y, false)?;
        let words = self.review.words.as_ref()?;
        self.review.selection = words.hit_selection(at, x, y, false, true);
        self.review.selecting = false;
        self.show_add_pill();
        Some(true)
    }

    /// The pointer moved: a selection being dragged follows it, and the
    /// control under it changes its hover. `true` when either repaints.
    pub(crate) fn review_pointer(&mut self, old: (f32, f32), x: f32, y: f32) -> bool {
        if !self.review.open {
            return self.review.menu
                && self.review_target_at(old.0, old.1) != self.review_target_at(x, y);
        }
        // Dragging the top edge: up grows the card, down shrinks it.
        if let Some((from, height)) = self.review.resizing {
            let tallest = self.review.room.max(MIN_PANEL_H);
            let to = (height + from - y).clamp(MIN_PANEL_H, tallest);
            let changed = super::remembered_height() != Some(to);
            super::remember_height(Some(to));
            return changed;
        }
        let mut changed = false;
        let (px, py) = self.review.pressed_at;
        let on_link = self.review.pressed_link.is_some()
            && (x - px).abs() < LINK_SLOP
            && (y - py).abs() < LINK_SLOP;
        if self.review.selecting
            && !on_link
            && let Some(index) = self.review_text_index(x, y, true)
            && let Some((anchor, focus)) = self.review.selection
            && focus != index
        {
            self.review.selection = Some((anchor, index));
            changed = true;
        }
        changed
            || self.review_target_at(old.0, old.1) != self.review_target_at(x, y)
            || self.review_link_at(old.0, old.1) != self.review_link_at(x, y)
    }

    /// A drag in the words ended: *Add to chat* is offered over what it
    /// selected, as over a reply's selection.
    pub(crate) fn review_release(&mut self) -> bool {
        if self.review.resizing.take().is_some() {
            return true;
        }
        let released = std::mem::take(&mut self.review.selecting);
        let link = self.review.pressed_link.take();
        if released && self.review_selected_text().is_some() {
            self.show_add_pill();
            return true;
        }
        // A press on a link that did not become a selection follows it.
        if let Some(url) = link {
            self.review.selection = None;
            return self.click_link(&url, self.pointer);
        }
        released
    }

    /// Whether `(x, y)` is on the card's top edge, which a drag moves —
    /// or a drag of it is under way.
    pub(crate) fn review_grip_at(&self, x: f32, y: f32) -> bool {
        self.review.resizing.is_some()
            || self.review.open
                && !self.review_full()
                && self.review.panel.is_some_and(|panel| {
                    x >= panel.x && x <= panel.x + panel.w && (y - panel.y).abs() <= GRIP
                })
    }

    /// The control drawn under `(x, y)`, enabled or not.
    pub(super) fn review_target_at(&self, x: f32, y: f32) -> Option<Part> {
        self.review
            .targets
            .iter()
            .find(|(_, rect, _)| rect.contains(x, y))
            .map(|(part, _, _)| *part)
    }

    /// The tooltip of the card's icon buttons and of Skip: the name, and
    /// the shortcut on its second line where there is one.
    pub(crate) fn review_tooltip_at(&self, x: f32, y: f32) -> Option<TooltipContent> {
        let (part, rect, _) = *self
            .review
            .targets
            .iter()
            .find(|(_, rect, _)| rect.contains(x, y))?;
        let (words, shortcut) = match part {
            Part::Previous => (
                Words::BotsReviewPrevious,
                Some(koru_keys::ShortcutId::ReviewPrevious),
            ),
            Part::Next => (
                Words::BotsReviewNext,
                Some(koru_keys::ShortcutId::ReviewNext),
            ),
            // The page's *Back to chat* says what it does in its own words.
            Part::Close if PAGE => return None,
            Part::Close => (Words::ViewerClose, None),
            Part::Expand => (Words::BotsReviewFullView, None),
            Part::Collapse => (Words::BotsReviewLeaveFullView, None),
            Part::RoutineMetrics => (Words::MetricsView, None),
            Part::EditRoutine => (Words::BotsRoutineInstructions, None),
            Part::Copy => (Words::AiReplyCopy, None),
            Part::Save => (Words::AiReplySave, None),
            Part::Skip => (
                Words::BotsReviewSkipToNext,
                Some(koru_keys::ShortcutId::ReviewSkip),
            ),
            Part::EditDraft => (Words::BotsReviewEditDraft, None),
            Part::Count => (Words::BotsReviewCountMenu, None),
            Part::ShowEvery => (Words::BotsReviewShowEvery, None),
            Part::Show(_)
            | Part::ClearAll
            | Part::ClearThese
            | Part::ConfirmClear
            | Part::ConfirmPause
            | Part::RememberClear
            | Part::AskPause
            | Part::CancelClear
            | Part::More
            | Part::Retry
            | Part::Ok
            | Part::RunAgain
            | Part::Action(_)
            | Part::Open(_)
            | Part::OpenConversation
            | Part::StopWaiting
            | Part::RunDetails
            | Part::RunFailedOnly
            | Part::RunShowAll => return None,
        };
        Some(
            TooltipContent::new(
                0x7265_7669_6577_0000 | part.code(),
                rect,
                t(self.lang, words),
            )
            .with_optional_shortcut(
                shortcut.and_then(|id| koru_keys::show_hint(id, koru_keys::Section::Tooltip)),
            ),
        )
    }

    /// Copy the whole result. A result the engine sends in parts is read
    /// to its end first; the parts land in [`State::copying`].
    pub(super) fn copy_review(&mut self, bot: BotId) -> bool {
        let Some(detail) = self.review_displayed() else {
            return false;
        };
        if detail.offset == 0 && detail.next.is_none() {
            let text = detail.text.clone();
            self.copy_text_with_feedback(&text, "Copied");
            return true;
        }
        let occurrence = detail.item.occurrence;
        if self.review.pending.is_some() && !self.review.failed {
            return false;
        }
        self.review.copying = Some((occurrence, String::new()));
        self.request_review(wire::Command::Review {
            bot,
            occurrence,
            offset: 0,
        })
    }

    /// One part of a result being copied arrived: read on, or copy.
    pub(super) fn copied_part(
        &mut self,
        bot: BotId,
        occurrence: Uuid,
        detail: wire::ReviewDetail,
    ) -> bool {
        let Some((_, mut words)) = self.review.copying.take() else {
            return false;
        };
        words.push_str(&detail.text);
        match detail.next {
            Some(next) if next > detail.offset => {
                self.review.copying = Some((occurrence, words));
                self.request_review(wire::Command::Review {
                    bot,
                    occurrence,
                    offset: next,
                })
            }
            _ => {
                self.copy_text_with_feedback(&words, "Copied");
                true
            }
        }
    }

    /// Save opens the chat's own name prompt, named after the Routine.
    pub(super) fn ask_review_save_name(&mut self) -> bool {
        let Some(detail) = self.review_displayed() else {
            return false;
        };
        let (reply, name) = (detail.item.reply, detail.item.name.clone());
        self.selected_destination = 0;
        self.save_name.set_text(&mut self.engine, &name);
        self.destination_open = Some(MessageId::from_uuid(reply));
        self.focus = Focus::SaveName;
        true
    }

    /// The name prompt's Save for a Routine result: the engine's copy of
    /// the whole result becomes a page in the Bot's workspace. An uncertain
    /// answer keeps the request, so saving again under the same name finds
    /// the page instead of making a second one. `None` when `message` is
    /// not the result on the card.
    pub(crate) fn save_review_result(&mut self, message: MessageId) -> Option<bool> {
        let (bot, _, _) = self.review_subject()?;
        let detail = self.review_displayed()?;
        if detail.item.reply != message.as_uuid() {
            return None;
        }
        let occurrence = detail.item.occurrence;
        let typed = self.save_name.value().trim().to_owned();
        let title = if typed.is_empty() {
            detail.item.name.clone()
        } else {
            typed
        };
        let command = match &self.review.saving {
            Some(
                kept @ wire::Command::SaveReview {
                    occurrence: kept_occurrence,
                    title: kept_title,
                    ..
                },
            ) if *kept_occurrence == occurrence && *kept_title == title => kept.clone(),
            _ => wire::Command::SaveReview {
                from_card: false,
                id: Uuid::new_v4(),
                bot,
                occurrence,
                title,
                document: Uuid::new_v4(),
            },
        };
        self.destination_open = None;
        self.focus = Focus::Composer;
        self.review.saving = Some(command.clone());
        // Another card request is in flight: the save follows it.
        if self.review.pending.is_some() && !self.review.failed {
            self.review.save_waiting = true;
            return Some(true);
        }
        Some(self.request_review(command))
    }
}
