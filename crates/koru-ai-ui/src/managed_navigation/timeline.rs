// SPDX-License-Identifier: MPL-2.0

//! The engine's Cards read already resolves immutable thread_reference rows,
//! including legacy references[0].thread. Keep the pointer's place and target
//! fixed when reading the live display facts. In particular a Routine's latest
//! reply or its document id cannot identify which firing a pointer described.

use super::*;
use koru_ai_core::bots::references::{
    MAX_REFERENCE_TARGETS, ReferenceStatus as Status, ReferenceSummary, ReferenceTarget,
};
use koru_draw::el::{ElState, Frame, FrameCx, Key, Leaf, Look, Ring, StateRecipe};
use koru_draw::theme::{FontWeight, IconSize, Ink, Line, Profile, Radius, Space, Surface, roles};
use vello::Scene;
use vello::kurbo::Affine;

pub(crate) type Stamp = (Uuid, u64);

pub(super) const INITIAL_VISIBLE: usize = 5;
pub(super) const PAGE_STEP: usize = 20;
const MAX_HEADER_FACES: usize = 3;

static GROUP_PILL_STATES: StateRecipe = StateRecipe {
    name: "Timeline group pill",
    base: Look::bg(Surface::Ground),
    selected: Look::NONE,
    hover: Look::bg(Surface::Chip),
    pressed: Look::bg(Surface::Chip),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

static GROUP_HEADER_STATES: StateRecipe = StateRecipe {
    name: "Timeline group header",
    base: Look::bg(Surface::Ground),
    selected: Look::NONE,
    hover: Look::bg(Surface::Chip),
    pressed: Look::bg(Surface::Chip),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

static GROUP_FILTER_STATES: StateRecipe = StateRecipe {
    name: "Timeline filter chip",
    base: Look::bg(Surface::Raised),
    selected: Look::NONE,
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

static GROUP_FILTER_ACTIVE_STATES: StateRecipe = StateRecipe {
    name: "Timeline filter chip active",
    base: Look::bg(Surface::Selected),
    selected: Look::NONE,
    hover: Look::bg(Surface::Selected),
    pressed: Look::bg(Surface::Selected),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

static GROUP_ROW_STATES: StateRecipe = StateRecipe {
    name: "Timeline group row",
    base: Look::NONE,
    selected: Look::NONE,
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum EntryKind {
    Message,
    Routine,
    Assigned,
}

impl EntryKind {
    fn sort_rank(self) -> u8 {
        match self {
            Self::Message => 0,
            Self::Routine => 1,
            Self::Assigned => 2,
        }
    }

    fn filter(self) -> GroupFilter {
        match self {
            Self::Message => GroupFilter::Messages,
            Self::Routine => GroupFilter::Routines,
            Self::Assigned => GroupFilter::Assigned,
        }
    }

    fn row_label(self, lang: koru_i18n::Lang) -> &'static str {
        match self {
            Self::Message => t(lang, Words::BotsTimelineKindMessage),
            Self::Routine => t(lang, Words::AssignRoutine),
            Self::Assigned => t(lang, Words::AssignTimeline),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum GroupFilter {
    #[default]
    All,
    Messages,
    Routines,
    Assigned,
}

impl GroupFilter {
    fn key_tag(self) -> &'static str {
        match self {
            Self::All => "timeline-group-filter-all",
            Self::Messages => "timeline-group-filter-messages",
            Self::Routines => "timeline-group-filter-routines",
            Self::Assigned => "timeline-group-filter-assigned",
        }
    }

    fn matches(self, kind: EntryKind) -> bool {
        match self {
            Self::All => true,
            Self::Messages => kind == EntryKind::Message,
            Self::Routines => kind == EntryKind::Routine,
            Self::Assigned => kind == EntryKind::Assigned,
        }
    }

    fn label(self, count: usize, lang: koru_i18n::Lang) -> String {
        let count = count.to_string();
        let key = match self {
            Self::All => Words::BotsTimelineFilterAll,
            Self::Messages => Words::BotsTimelineFilterMessages,
            Self::Routines => Words::BotsTimelineFilterRoutines,
            Self::Assigned => Words::BotsTimelineFilterAssigned,
        };
        koru_i18n::fill(t(lang, key), &[&count])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ExpandedState {
    pub visible_limit: usize,
    pub filter: GroupFilter,
}

impl ExpandedState {
    pub(super) fn initial() -> Self {
        Self {
            visible_limit: INITIAL_VISIBLE,
            filter: GroupFilter::All,
        }
    }
}

pub(super) fn group_toggle_key(id: Uuid) -> Key {
    Key::model(id.as_u128(), "timeline-group-toggle")
}

pub(super) fn group_filter_key(id: Uuid, filter: GroupFilter) -> Key {
    Key::model(id.as_u128(), filter.key_tag())
}

pub(super) fn group_more_key(id: Uuid) -> Key {
    Key::model(id.as_u128(), "timeline-group-more")
}

pub(super) fn entry_key(card_id: Uuid) -> Key {
    Key::model(card_id.as_u128(), "timeline-group-entry")
}

#[derive(Clone)]
pub(super) struct Entry {
    pub card_id: Uuid,
    pub kind: EntryKind,
    pub bot: koru_ai_core::bots::BotId,
    pub bot_name: String,
    pub thread: ChatId,
    pub source_id: Uuid,
    pub source_label: String,
    pub title: String,
    pub status: Status,
    pub detail: String,
    pub when: String,
}

pub(super) struct Group {
    pub id: Uuid,
    pub bot: koru_ai_core::bots::BotId,
    pub bot_name: String,
    pub entries: Vec<Entry>,
    pub expanded: bool,
    pub visible_limit: usize,
    pub filter: GroupFilter,
    pub lang: koru_i18n::Lang,
    // This group belongs to one navigation layout. Resizing, changing
    // faces, refreshing the data or toggling the drawer replaces the row.
    pub(super) layout: std::cell::OnceCell<GroupLayout>,
}

/// Keep the tree and targets in row-local coordinates so even scrolling
/// needs only a translation. Only interaction and theme vary between paints.
pub(super) struct GroupLayout {
    tree: koru_draw::el::El,
    area: Rect,
    hits: Vec<koru_draw::el::HitRegion>,
    frame: std::cell::RefCell<Frame>,
}

impl GroupLayout {
    pub(super) fn measure(tree: koru_draw::el::El, width: f32) -> Self {
        let tree = koru_draw::el::col("Bot thread slot").child(tree);
        let probe = Rect::new(0., 0., width, f32::from(u16::MAX));
        let area = questions::elements::layout(&tree, probe, FrameCx::root())
            .rect_of("Bot message thread")
            .expect("thread row exists");
        let frame = questions::elements::layout(&tree, area, FrameCx::root());
        Self {
            hits: frame.hits(),
            tree,
            area,
            frame: std::cell::RefCell::new(frame),
        }
    }

    pub(super) fn height(&self) -> f32 {
        self.area.h
    }

    pub(super) fn hit(&self, rect: Rect, (x, y): (f32, f32)) -> Option<Key> {
        // Match Frame::hit_at's half-open bounds at adjoining targets.
        let (x, y) = (x - rect.x, y - rect.y);
        self.hits
            .iter()
            .rev()
            .find(|hit| {
                let r = hit.region;
                x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
            })
            .map(|hit| hit.key)
    }

    pub(super) fn paint(
        &self,
        canvas: &mut Scene,
        root: Affine,
        engine: &mut TextEngine,
        rect: Rect,
        pointer: Option<(f32, f32)>,
        focused: Option<Key>,
    ) {
        let cx = FrameCx::root().with_interaction(koru_draw::el::Interaction {
            hot: pointer.and_then(|p| self.hit(rect, p)),
            pressed: None,
            focused,
        });
        let mut frame = self.frame.borrow_mut();
        if frame.cx.interaction != cx.interaction || !std::ptr::eq(frame.cx.palette(), cx.palette())
        {
            *frame = questions::elements::layout(&self.tree, self.area, cx);
        }
        let at = root * Affine::translate((rect.x as f64, rect.y as f64));
        frame.paint(&self.tree, canvas, at, engine);
        paint_group_border(&frame, canvas, at);
    }
}

impl Group {
    pub(super) fn distinct_bots(&self) -> Vec<(koru_ai_core::bots::BotId, &str)> {
        let mut bots: Vec<(koru_ai_core::bots::BotId, &str)> = Vec::new();
        for entry in &self.entries {
            if !bots.iter().any(|(id, _)| *id == entry.bot) {
                bots.push((entry.bot, entry.bot_name.as_str()));
            }
        }
        bots
    }

    pub(super) fn has_multiple_bots(&self) -> bool {
        self.distinct_bots().len() > 1
    }

    fn present_kinds(&self) -> Vec<(EntryKind, usize)> {
        let mut counts = [
            (EntryKind::Message, 0usize),
            (EntryKind::Routine, 0usize),
            (EntryKind::Assigned, 0usize),
        ];
        for entry in &self.entries {
            match entry.kind {
                EntryKind::Message => counts[0].1 += 1,
                EntryKind::Routine => counts[1].1 += 1,
                EntryKind::Assigned => counts[2].1 += 1,
            }
        }
        let mut present: Vec<(EntryKind, usize)> =
            counts.into_iter().filter(|(_, n)| *n > 0).collect();
        present.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.0.sort_rank().cmp(&b.0.sort_rank()))
        });
        present
    }

    pub(super) fn is_mixed_kinds(&self) -> bool {
        self.present_kinds().len() > 1
    }

    pub(super) fn active_filter(&self) -> GroupFilter {
        if !self.is_mixed_kinds() {
            return GroupFilter::All;
        }
        if self
            .entries
            .iter()
            .any(|entry| self.filter.matches(entry.kind))
        {
            self.filter
        } else {
            GroupFilter::All
        }
    }

    pub(super) fn filter_options(&self) -> Vec<(GroupFilter, usize)> {
        if !self.is_mixed_kinds() {
            return Vec::new();
        }
        let mut options = vec![(GroupFilter::All, self.entries.len())];
        for (kind, count) in self.present_kinds() {
            options.push((kind.filter(), count));
        }
        options
    }

    pub(super) fn filtered_entries(&self) -> Vec<&Entry> {
        let filter = self.active_filter();
        self.entries
            .iter()
            .filter(|entry| filter.matches(entry.kind))
            .collect()
    }

    pub(super) fn visible_count(&self) -> usize {
        if self.expanded {
            self.filtered_entries().len().min(self.visible_limit)
        } else {
            0
        }
    }

    pub(super) fn visible_entries(&self) -> Vec<&Entry> {
        let count = self.visible_count();
        self.filtered_entries().into_iter().take(count).collect()
    }

    pub(super) fn remaining_count(&self) -> usize {
        self.filtered_entries()
            .len()
            .saturating_sub(self.visible_count())
    }

    pub(super) fn has_more(&self) -> bool {
        self.expanded && self.remaining_count() > 0
    }

    pub(super) fn focus_stops(&self) -> usize {
        if self.expanded {
            1 + self.filter_options().len() + self.visible_count() + usize::from(self.has_more())
        } else {
            1
        }
    }

    pub(super) fn focus_key(&self, cursor: usize) -> Key {
        if !self.expanded || cursor == 0 {
            return group_toggle_key(self.id);
        }
        let filters = self.filter_options();
        if cursor <= filters.len() {
            return group_filter_key(self.id, filters[cursor - 1].0);
        }
        let row_idx = cursor - 1 - filters.len();
        let visible = self.visible_entries();
        if let Some(entry) = visible.get(row_idx) {
            return entry_key(entry.card_id);
        }
        if self.has_more() {
            return group_more_key(self.id);
        }
        group_toggle_key(self.id)
    }

    pub(super) fn single_routine_name(&self) -> Option<&str> {
        let first = self.entries.first()?;
        if first.kind != EntryKind::Routine || first.title.is_empty() {
            return None;
        }
        self.entries
            .iter()
            .all(|entry| {
                entry.kind == EntryKind::Routine
                    && entry.bot == first.bot
                    && entry.source_id == first.source_id
                    && entry.title == first.title
            })
            .then_some(first.title.as_str())
    }

    fn single_bot_messages_name(&self) -> Option<&str> {
        let first = self.entries.first()?;
        if first.kind != EntryKind::Message || first.bot_name.is_empty() {
            return None;
        }
        self.entries
            .iter()
            .all(|entry| entry.kind == EntryKind::Message && entry.bot == first.bot)
            .then_some(first.bot_name.as_str())
    }

    pub(super) fn done_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.status == Status::Replied)
            .count()
    }

    fn latest_when(&self) -> Option<&str> {
        self.entries
            .iter()
            .rev()
            .map(|entry| entry.when.as_str())
            .find(|s| !s.is_empty())
    }

    pub(super) fn kind_summary_lead(&self) -> String {
        self.present_kinds()
            .into_iter()
            .map(|(kind, count)| {
                let count_str = count.to_string();
                match (kind, count) {
                    (EntryKind::Routine, 1) => {
                        t(self.lang, Words::BotsTimelineOneRoutineRun).to_owned()
                    }
                    (EntryKind::Routine, _) => {
                        koru_i18n::fill(t(self.lang, Words::BotsRoutineTimelineRuns), &[&count_str])
                    }
                    (EntryKind::Message, 1) => {
                        t(self.lang, Words::BotsTimelineOneMessage).to_owned()
                    }
                    (EntryKind::Message, _) => {
                        koru_i18n::fill(t(self.lang, Words::BotsTimelineMessages), &[&count_str])
                    }
                    (EntryKind::Assigned, _) => koru_i18n::fill(
                        t(self.lang, Words::BotsTimelineAssignedCount),
                        &[&count_str],
                    ),
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn source_breakdown(&self, include_counts: bool) -> String {
        let mut counts: Vec<(EntryKind, Uuid, &str, usize, usize)> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if let Some(bucket) = counts.iter_mut().find(|(kind, id, label, _, _)| {
                *kind == entry.kind && *id == entry.source_id && *label == entry.source_label
            }) {
                bucket.3 += 1;
            } else {
                counts.push((
                    entry.kind,
                    entry.source_id,
                    entry.source_label.as_str(),
                    1,
                    index,
                ));
            }
        }
        counts.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.4.cmp(&b.4)));
        let mut parts = Vec::new();
        for (_, _, label, n, _) in counts.iter().take(3) {
            if include_counts && *n > 1 {
                parts.push(format!("{label} ({n})"));
            } else {
                parts.push((*label).to_owned());
            }
        }
        let mut breakdown = parts.join(", ");
        if counts.len() > 3 {
            breakdown.push_str(&format!(" +{}", counts.len() - 3));
        }
        breakdown
    }

    fn any_kind_has_multiple_sources(&self) -> bool {
        for (kind, _) in self.present_kinds() {
            let mut seen: Vec<(Uuid, &str)> = Vec::new();
            for entry in self.entries.iter().filter(|e| e.kind == kind) {
                let pair = (entry.source_id, entry.source_label.as_str());
                if !seen.contains(&pair) {
                    seen.push(pair);
                    if seen.len() > 1 {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub(super) fn collapsed_copy(&self) -> (String, String) {
        let count = self.entries.len().to_string();
        let done = self.done_count();
        if let Some(name) = self.single_routine_name() {
            let mut detail = if done == self.entries.len() {
                format!(
                    "· {}",
                    koru_i18n::fill(t(self.lang, Words::BotsRoutineTimelineRunsDone), &[&count])
                )
            } else {
                let runs = koru_i18n::fill(t(self.lang, Words::BotsRoutineTimelineRuns), &[&count]);
                if done > 0 {
                    let done_str = done.to_string();
                    format!(
                        "· {runs} · {}",
                        koru_i18n::fill(
                            t(self.lang, Words::BotsRoutineTimelineDoneCount),
                            &[&done_str]
                        )
                    )
                } else {
                    format!("· {runs}")
                }
            };
            if let Some(latest) = self.latest_when() {
                detail.push_str(" · ");
                detail.push_str(latest);
            }
            return (name.to_owned(), detail);
        }

        if let Some(bot_name) = self.single_bot_messages_name() {
            let msgs = koru_i18n::fill(t(self.lang, Words::BotsTimelineMessages), &[&count]);
            let mut detail = format!("· {msgs}");
            if let Some(latest) = self.latest_when() {
                detail.push_str(" · ");
                detail.push_str(latest);
            }
            return (bot_name.to_owned(), detail);
        }

        let lead = self.kind_summary_lead();
        let include_counts = !self.is_mixed_kinds() || self.any_kind_has_multiple_sources();
        let breakdown = self.source_breakdown(include_counts);
        let mut detail = if breakdown.is_empty() {
            String::new()
        } else {
            format!("· {breakdown}")
        };
        if let Some(latest) = self.latest_when() {
            if !detail.is_empty() {
                detail.push(' ');
            }
            detail.push_str("· ");
            detail.push_str(latest);
        }
        (lead, detail)
    }

    pub(super) fn more_label(&self) -> String {
        let step = self.remaining_count().min(PAGE_STEP);
        let count = step.to_string();
        let effective_kind = if !self.is_mixed_kinds() {
            self.entries.first().map(|entry| entry.kind)
        } else {
            match self.active_filter() {
                GroupFilter::Routines => Some(EntryKind::Routine),
                GroupFilter::Messages => Some(EntryKind::Message),
                GroupFilter::Assigned => Some(EntryKind::Assigned),
                GroupFilter::All => None,
            }
        };
        match effective_kind {
            Some(EntryKind::Routine) => {
                if step == 1 {
                    t(self.lang, Words::BotsRoutineTimelineShowOneMore).to_owned()
                } else {
                    koru_i18n::fill(t(self.lang, Words::BotsRoutineTimelineShowMore), &[&count])
                }
            }
            Some(EntryKind::Message) => {
                if step == 1 {
                    t(self.lang, Words::BotsTimelineShowOneMoreMessage).to_owned()
                } else {
                    koru_i18n::fill(t(self.lang, Words::BotsTimelineShowMoreMessages), &[&count])
                }
            }
            Some(EntryKind::Assigned) | None => {
                koru_i18n::fill(t(self.lang, Words::BotsTimelineShowMoreItems), &[&count])
            }
        }
    }
}

struct StatusDotLeaf(Status);

impl Leaf for StatusDotLeaf {
    fn measure(&self, _: Option<f32>) -> (f32, f32) {
        let size = Space::S1_5.px(Profile::Desktop);
        (size, size)
    }

    fn paint(
        &self,
        scene: &mut Scene,
        root: Affine,
        _engine: &mut TextEngine,
        at: Rect,
        cx: &FrameCx,
        _state: ElState,
    ) {
        let radius = at.w.min(at.h) * 0.5;
        let color = match self.0 {
            Status::Replied => Ink::Success.of(cx.palette()),
            _ => Ink::Hint.of(cx.palette()),
        };
        koru_draw::scene::fill(
            scene,
            root,
            color,
            &koru_draw::scene::circle(at.x + at.w * 0.5, at.y + at.h * 0.5, radius),
        );
    }
}

#[derive(Default)]
pub(crate) struct Batch {
    pub stamp: Option<Stamp>,
    pub items: HashMap<Uuid, ReferenceSummary>,
    pub unchanged: bool,
}

fn target(card: &wire::Card) -> Option<ReferenceTarget> {
    if !card.dispatches.is_empty() {
        return None;
    }
    let thread = card.thread?;
    Some(match &card.routine {
        Some(result) => ReferenceTarget::RoutineOccurrence {
            thread,
            occurrence: result.occurrence,
        },
        None => ReferenceTarget::Conversation { thread },
    })
}

pub(crate) fn read(
    cards: &[wire::Card],
    previous: Option<Stamp>,
    stamp: Option<Stamp>,
    mut fetch: impl FnMut(Vec<ReferenceTarget>) -> Option<Vec<ReferenceSummary>>,
) -> Batch {
    if stamp.is_some() && previous == stamp {
        return Batch {
            stamp,
            unchanged: true,
            ..Default::default()
        };
    }
    let mut result = Batch {
        stamp,
        ..Default::default()
    };
    for page in cards.chunks(MAX_REFERENCE_TARGETS) {
        let mut targets = Vec::new();
        for target in page.iter().filter_map(target) {
            if !targets.contains(&target) {
                targets.push(target)
            }
        }
        if targets.is_empty() {
            continue;
        }
        let Some(items) = fetch(targets) else {
            return Batch::default();
        };
        for card in page {
            if let Some(item) = items.iter().find(|s| Some(s.target) == target(card)) {
                result.items.insert(card.id, item.clone());
            }
        }
    }
    result
}

fn describe_detail(summary: &ReferenceSummary, lang: koru_i18n::Lang) -> String {
    let mut detail = t(
        lang,
        match summary.status {
            Status::Working => Words::AiAgentWorking,
            Status::NeedsYou => Words::DelegateRunNeedsYou,
            Status::Replied => Words::AiAgentOutcomeDone,
            Status::Stopped => Words::DelegateRunStopped,
            Status::Failed => Words::AiAgentOutcomeFailed,
            Status::Skipped => Words::BotsRoutineSkippedBusyShort,
            Status::Missed => Words::BotsRoutineMissedShort,
            Status::Idle => Words::BotsChildOpenConversation,
        },
    )
    .to_owned();
    if let Some(ms) = summary.duration_ms {
        let time = koru_i18n::time::elapsed(lang, ms);
        detail.push_str(" · ");
        if summary.status == Status::Working {
            detail.push_str(&time)
        } else {
            detail.push_str(&koru_i18n::fill(t(lang, Words::AssignTook), &[&time]))
        }
    }
    if let Some(artifact) = &summary.primary_artifact
        && !artifact.title.is_empty()
    {
        detail.push_str(" · ");
        detail.push_str(&artifact.title);
    }
    detail
}

fn resolved_subject<'a>(card: &'a wire::Card, summary: Option<&'a ReferenceSummary>) -> &'a str {
    summary
        .and_then(|s| s.origin.as_ref())
        .map(|o| o.title_snapshot.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| summary.map(|s| s.title.as_str()).filter(|s| !s.is_empty()))
        .unwrap_or(&card.title)
}

pub(super) fn collapsible_entry(
    card: &wire::Card,
    summary: Option<&ReferenceSummary>,
    lang: koru_i18n::Lang,
    now_ms: i64,
) -> Option<Entry> {
    let (Some(bot), Some(thread)) = (card.bot, card.thread) else {
        return None;
    };
    let summary = summary?;
    if !matches!(
        summary.status,
        Status::Replied | Status::Skipped | Status::Missed | Status::Stopped | Status::Idle
    ) {
        return None;
    }
    let subject = resolved_subject(card, Some(summary));
    let (kind, source_id, source_label, title, ts_ms) = if let Some(routine) = card.routine.as_ref()
    {
        let routine_name = if !subject.is_empty() {
            subject.to_owned()
        } else {
            t(lang, Words::AssignRoutine).to_owned()
        };
        let ts = if routine.at_ms > 0 {
            routine.at_ms
        } else {
            summary.updated_at_ms
        };
        (
            EntryKind::Routine,
            routine.routine,
            routine_name.clone(),
            routine_name,
            ts,
        )
    } else if summary.origin.is_some() {
        let assigned_name = if !subject.is_empty() {
            subject.to_owned()
        } else {
            t(lang, Words::AssignTimeline).to_owned()
        };
        (
            EntryKind::Assigned,
            thread.as_uuid(),
            assigned_name.clone(),
            assigned_name,
            summary.updated_at_ms,
        )
    } else {
        let source_label = if !card.bot_name.is_empty() {
            card.bot_name.clone()
        } else if !subject.is_empty() {
            subject.to_owned()
        } else {
            t(lang, Words::BotsTimelineKindMessage).to_owned()
        };
        let title = if !subject.is_empty() {
            subject.to_owned()
        } else {
            source_label.clone()
        };
        (
            EntryKind::Message,
            bot.as_uuid(),
            source_label,
            title,
            summary.updated_at_ms,
        )
    };
    let when = if ts_ms > 0 {
        koru_i18n::time::relative_narrow(lang, ts_ms, now_ms)
    } else {
        String::new()
    };
    Some(Entry {
        card_id: card.id,
        kind,
        bot,
        bot_name: card.bot_name.clone(),
        thread,
        source_id,
        source_label,
        title,
        status: summary.status,
        detail: describe_detail(summary, lang),
        when,
    })
}

pub(super) fn collapse_entries(
    rows: &mut Vec<Row>,
    collapsible: &mut HashMap<Uuid, Entry>,
    expanded: &HashMap<Uuid, ExpandedState>,
    lang: koru_i18n::Lang,
) {
    if collapsible.len() < 2 {
        return;
    }
    let input = std::mem::take(rows);
    let mut output = Vec::with_capacity(input.len());
    let mut streak: Vec<(Row, Entry)> = Vec::new();

    let flush = |streak: &mut Vec<(Row, Entry)>, output: &mut Vec<Row>| {
        if streak.is_empty() {
            return;
        }
        if streak.len() == 1 {
            let (single, _) = streak.pop().unwrap();
            output.push(single);
            return;
        }
        let first_before = streak[0].0.before;
        let first_after = streak[0].0.after;
        let entries: Vec<Entry> = streak.drain(..).map(|(_, entry)| entry).collect();
        let id = entries[0].card_id;
        let bot = entries[0].bot;
        let bot_name = entries[0].bot_name.clone();
        let state = entries
            .iter()
            .find_map(|entry| expanded.get(&entry.card_id).copied());
        let mut group = Group {
            id,
            bot,
            bot_name,
            entries,
            expanded: state.is_some(),
            visible_limit: state.map_or(INITIAL_VISIBLE, |s| s.visible_limit),
            filter: state.map_or(GroupFilter::All, |s| s.filter),
            lang,
            layout: Default::default(),
        };
        group.filter = group.active_filter();
        let (lead, detail) = group.collapsed_copy();
        output.push(Row {
            id,
            heading: lead,
            body: detail,
            label: t(lang, Words::BotsChildOpenConversation).into(),
            action: Some(Action::TimelineGroup),
            before: first_before,
            after: first_after,
            top: f32::NAN,
            height: 0.0,
            targets: Vec::new(),
            replies: Vec::new(),
            routine: false,
            timeline_group: Some(std::rc::Rc::new(group)),
            stalled: None,
            tile: None,
            handoff: None,
        });
    };

    for row in input {
        let next_entry = matches!(row.action, Some(Action::Timeline(..)))
            .then(|| collapsible.remove(&row.id))
            .flatten();
        let same_streak = match (streak.last(), &next_entry) {
            (Some((prev, _)), Some(_)) => prev.before == row.before && prev.after == row.after,
            (None, Some(_)) => true,
            _ => false,
        };
        if same_streak {
            streak.push((row, next_entry.expect("streak item has timeline entry")));
        } else {
            flush(&mut streak, &mut output);
            if let Some(entry) = next_entry {
                streak.push((row, entry));
            } else {
                output.push(row);
            }
        }
    }
    flush(&mut streak, &mut output);
    *rows = output;
}

pub(super) fn describe(
    card: &wire::Card,
    summary: Option<&ReferenceSummary>,
    lang: koru_i18n::Lang,
) -> (String, String) {
    let routine = card.routine.is_some();
    let assigned = !routine && summary.is_some_and(|s| s.origin.is_some());
    let subject = resolved_subject(card, summary);
    let title = if routine || assigned {
        let mut prefix = t(
            lang,
            if routine {
                Words::AssignRoutine
            } else {
                Words::AssignTimeline
            },
        )
        .to_owned();
        if !subject.is_empty() && subject != prefix {
            prefix.push_str(" › ");
            prefix.push_str(subject);
        }
        prefix
    } else if !subject.is_empty() {
        // Conversation/message rows already paint the Bot chip directly to the
        // left, so drop the redundant "{bot} › " prefix on single rows.
        subject.to_owned()
    } else {
        card.bot_name.clone()
    };
    let Some(summary) = summary else {
        return (title, t(lang, Words::BotsChildOpenConversation).into());
    };
    (title, describe_detail(summary, lang))
}

pub(super) fn group_tree(
    group: &Group,
    engine: &mut TextEngine,
    faces: &HashMap<Uuid, u8>,
    width: f32,
) -> koru_draw::el::El {
    if group.expanded {
        expanded_group_tree(group, engine, faces, width)
    } else {
        collapsed_group_tree(group, engine, faces, width)
    }
}

fn faces_el(
    bots: &[(koru_ai_core::bots::BotId, &str)],
    faces: &HashMap<Uuid, u8>,
    size: f32,
) -> (koru_draw::el::El, f32) {
    use koru_draw::el::{leaf, row};
    let shown: Vec<_> = bots.iter().copied().take(MAX_HEADER_FACES).collect();
    if shown.len() <= 1 {
        let (bot, name) = shown
            .first()
            .copied()
            .unwrap_or((koru_ai_core::bots::BotId::from_uuid(Uuid::nil()), ""));
        let face = faces.get(&bot.as_uuid()).copied().unwrap_or_default();
        return (
            leaf("Bot identity", chip::BotFaceLeaf::new(face, name, size)).decorative(),
            size,
        );
    }
    let gap = Space::S0_5.px(Profile::Desktop);
    let mut stack = row("Bot identities").gap(Space::S0_5).items_center();
    for (bot, name) in &shown {
        let face = faces.get(&bot.as_uuid()).copied().unwrap_or_default();
        stack = stack
            .child(leaf("Bot identity", chip::BotFaceLeaf::new(face, *name, size)).decorative());
    }
    let total_w = shown.len() as f32 * size + (shown.len() - 1) as f32 * gap;
    (stack, total_w)
}

fn collapsed_group_tree(
    group: &Group,
    engine: &mut TextEngine,
    faces: &HashMap<Uuid, u8>,
    width: f32,
) -> koru_draw::el::El {
    use koru_draw::el::{Action as ElAction, Length, Role, icon, row, spacer, text};
    let bots = group.distinct_bots();
    let (lead, detail) = group.collapsed_copy();
    let max_pill = (width - 2.0 * Space::S3.px(Profile::Desktop)).max(1.0);
    let pad_x = Space::S3.px(Profile::Desktop);
    let gap = Space::S1_5.px(Profile::Desktop);
    let face_size = IconSize::M.px(Profile::Desktop);
    let chevron_size = IconSize::XS.px(Profile::Desktop);
    let (faces_node, faces_w) = faces_el(&bots, faces, face_size);

    let mut lead_style = role::meta();
    lead_style.weight = FontWeight::SemiBold;
    let lead_nat = engine.simple_layout(&lead, lead_style).width();
    let detail_nat = if detail.is_empty() {
        0.0
    } else {
        engine.simple_layout(&detail, role::meta()).width()
    };

    let missed_count = group
        .entries
        .iter()
        .filter(|e| e.status == Status::Missed)
        .count();
    let missed_label = (missed_count > 0).then(|| {
        let count_str = missed_count.to_string();
        koru_i18n::fill(t(group.lang, Words::BotsAllowanceOutMissed), &[&count_str])
    });
    let fixed_chrome = pad_x * 2.0 + faces_w + chevron_size + gap * 2.0;
    let missed_text_w = missed_label.as_deref().map_or(0.0, |label| {
        engine
            .simple_layout(label, lead_style)
            .width()
            .min(((max_pill - fixed_chrome) * 0.45).max(1.0))
    });
    let missed_chrome = if missed_label.is_some() {
        missed_text_w + gap
    } else {
        0.0
    };
    let text_budget = (max_pill - fixed_chrome - missed_chrome).max(1.0);
    let show_detail = !detail.is_empty() && text_budget > lead_nat + gap + 24.0;
    let lead_w = if show_detail {
        lead_nat
    } else {
        lead_nat.min(text_budget)
    };
    let detail_w = if show_detail {
        detail_nat.min((text_budget - lead_w - gap).max(1.0))
    } else {
        0.0
    };

    let toggle_key = group_toggle_key(group.id);
    let accessible_name = if group.has_multiple_bots() || group.single_bot_messages_name().is_some()
    {
        if detail.is_empty() {
            lead.clone()
        } else {
            format!("{lead} {detail}")
        }
    } else if detail.is_empty() {
        format!("{} · {lead}", group.bot_name)
    } else {
        format!("{} · {lead} {detail}", group.bot_name)
    };
    let mut pill = row("Timeline group pill")
        .pad_x(Space::S3)
        .pad_y(Space::S1)
        .gap(Space::S1_5)
        .radius(Radius::Full)
        .items_center()
        .id(toggle_key)
        .states(&GROUP_PILL_STATES)
        .hit()
        .focusable()
        .action(ElAction::Click)
        .semantics(Role::Button)
        .name_text(accessible_name)
        .child(faces_node)
        .child(
            text(&lead)
                .named("Timeline group lead")
                .role(roles::META)
                .ink(Ink::Primary)
                .emphasis(true)
                .w(Length::Runtime(lead_w, "measured timeline group lead"))
                .truncate(),
        );
    if show_detail {
        pill = pill.child(
            text(&detail)
                .named("Timeline group breakdown")
                .role(roles::META)
                .ink(Ink::Secondary)
                .w(Length::Runtime(
                    detail_w,
                    "measured timeline group breakdown",
                ))
                .truncate(),
        );
    }
    if let Some(missed) = missed_label {
        pill = pill.child(
            text(missed)
                .named("Timeline group missed badge")
                .role(roles::META)
                .ink(Ink::Notice)
                .emphasis(true)
                .w(Length::Runtime(
                    missed_text_w,
                    "measured timeline group missed badge",
                ))
                .truncate(),
        );
    }
    pill = pill.child(
        icon(koru_draw::icons::CARET_DOWN, IconSize::XS)
            .decorative()
            .ink(Ink::Secondary),
    );

    row("Bot message thread")
        .pad_y(Space::S1)
        .child(spacer())
        .child(pill)
        .child(spacer())
}

fn filter_bar_tree(
    group: &Group,
    engine: &mut TextEngine,
    row_inner: f32,
) -> Option<koru_draw::el::El> {
    use koru_draw::el::{Action as ElAction, Length, Role, col, row, text};
    let options = group.filter_options();
    if options.is_empty() {
        return None;
    }
    let active = group.active_filter();
    let chip_pad_x = Space::S2_5.px(Profile::Desktop);
    let chip_gap = Space::S1_5.px(Profile::Desktop);
    let mut bold_hint = role::hint();
    bold_hint.weight = FontWeight::SemiBold;

    let mut lines = col("Timeline group filters")
        .bg(Surface::Ground)
        .pad_x(Space::S3)
        .pad_y(Space::S1_5)
        .gap(Space::S1_5);
    let mut line = row("Filter row").gap(Space::S1_5).items_center();
    let mut used = 0.0;

    for (filter, count) in options {
        let selected = filter == active;
        let label = filter.label(count, group.lang);
        let style = if selected { bold_hint } else { role::hint() };
        let text_nat = engine.simple_layout(&label, style).width();
        let max_text = (row_inner - chip_pad_x * 2.0).max(1.0);
        let text_w = text_nat.min(max_text);
        let chip_w = text_w + chip_pad_x * 2.0;

        if used > 0.0 && used + chip_gap + chip_w > row_inner {
            lines = lines.child(line);
            line = row("Filter row").gap(Space::S1_5).items_center();
            used = 0.0;
        }
        let chip = row("Timeline filter chip")
            .pad_x(Space::S2_5)
            .pad_y(Space::S0_5)
            .radius(Radius::Full)
            .items_center()
            .id(group_filter_key(group.id, filter))
            .states(if selected {
                &GROUP_FILTER_ACTIVE_STATES
            } else {
                &GROUP_FILTER_STATES
            })
            .hit()
            .focusable()
            .action(ElAction::Click)
            .semantics(Role::Button)
            .name_text(&label)
            .child(
                text(&label)
                    .named("Filter label")
                    .role(roles::HINT)
                    .ink(if selected {
                        Ink::Primary
                    } else {
                        Ink::Secondary
                    })
                    .emphasis(selected)
                    .w(Length::Runtime(text_w, "measured filter chip label"))
                    .truncate(),
            );
        line = line.child(chip);
        used += if used == 0.0 {
            chip_w
        } else {
            chip_gap + chip_w
        };
    }
    lines = lines.child(line);
    Some(lines)
}

fn expanded_group_tree(
    group: &Group,
    engine: &mut TextEngine,
    faces: &HashMap<Uuid, u8>,
    width: f32,
) -> koru_draw::el::El {
    use koru_draw::el::{
        Action as ElAction, Length, Role, col, divider, icon, leaf, row, spacer, text,
    };
    let card_w = (width - 2.0 * Space::S3.px(Profile::Desktop)).max(1.0);
    let row_inner = (card_w - 2.0 * Space::S3.px(Profile::Desktop)).max(1.0);
    let show_wide_extras = card_w >= 260.0;
    let multi_bot = group.has_multiple_bots();
    let mixed_all = group.is_mixed_kinds() && group.active_filter() == GroupFilter::All;

    let summary_text = group.kind_summary_lead();
    let done = group.done_count();
    let done_phrase = (done > 0).then(|| {
        let done_str = done.to_string();
        koru_i18n::fill(
            t(group.lang, Words::BotsRoutineTimelineDoneCount),
            &[&done_str],
        )
    });

    let collapse_key = group_toggle_key(group.id);
    let collapse_words = t(group.lang, Words::BotsRoutineTimelineCollapse);
    let mut collapse_cue = row("Collapse control").gap(Space::S1).items_center();
    let collapse_cue_w = if show_wide_extras {
        collapse_cue = collapse_cue.child(
            text(collapse_words)
                .named("Collapse label")
                .role(roles::HINT)
                .ink(Ink::Secondary),
        );
        engine.simple_layout(collapse_words, role::hint()).width()
            + Space::S1.px(Profile::Desktop)
            + IconSize::XS.px(Profile::Desktop)
    } else {
        IconSize::XS.px(Profile::Desktop)
    };
    collapse_cue = collapse_cue.child(
        icon(koru_draw::icons::CARET_UP, IconSize::XS)
            .decorative()
            .ink(Ink::Secondary),
    );

    let gap = Space::S2.px(Profile::Desktop);
    let header = if multi_bot {
        let bots = group.distinct_bots();
        let (faces_node, faces_w) = faces_el(&bots, faces, IconSize::M.px(Profile::Desktop));
        let done_meta = done_phrase
            .as_ref()
            .map(|p| format!("· {p}"))
            .unwrap_or_default();
        let mut lead_style = role::meta();
        lead_style.weight = FontWeight::SemiBold;
        let lead_nat = engine.simple_layout(&summary_text, lead_style).width();
        let header_budget = (row_inner - faces_w - collapse_cue_w - gap * 2.0).max(1.0);
        let show_done = !done_meta.is_empty() && header_budget > lead_nat + gap + 24.0;
        let accessible = if done_meta.is_empty() {
            format!("{summary_text} · {collapse_words}")
        } else {
            format!("{summary_text} {done_meta} · {collapse_words}")
        };
        let mut hdr = row("Timeline group header")
            .pad_x(Space::S3)
            .pad_y(Space::S2)
            .gap(Space::S2)
            .radius_top(Radius::XL)
            .items_center()
            .id(collapse_key)
            .states(&GROUP_HEADER_STATES)
            .hit()
            .focusable()
            .action(ElAction::Click)
            .semantics(Role::Button)
            .name_text(accessible)
            .child(faces_node);
        if show_done {
            hdr = hdr
                .child(
                    text(&summary_text)
                        .named("Timeline group lead")
                        .role(roles::META)
                        .ink(Ink::Primary)
                        .emphasis(true)
                        .w(Length::Runtime(lead_nat, "measured timeline header lead"))
                        .truncate(),
                )
                .child(
                    text(&done_meta)
                        .named("Timeline group summary")
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .fill()
                        .truncate(),
                );
        } else {
            hdr = hdr.child(
                text(&summary_text)
                    .named("Timeline group lead")
                    .role(roles::META)
                    .ink(Ink::Primary)
                    .emphasis(true)
                    .fill()
                    .truncate(),
            );
        }
        hdr.child(collapse_cue)
    } else {
        let face = faces.get(&group.bot.as_uuid()).copied().unwrap_or_default();
        let header_meta = match &done_phrase {
            Some(done_str) => format!("· {summary_text} · {done_str}"),
            None => format!("· {summary_text}"),
        };
        let bot_chip =
            chip::BotChip::bounded(engine, face, &group.bot_name, (row_inner * 0.4).max(24.0))
                .with_hover_parent(collapse_key);
        row("Timeline group header")
            .pad_x(Space::S3)
            .pad_y(Space::S2)
            .gap(Space::S2)
            .radius_top(Radius::XL)
            .items_center()
            .id(collapse_key)
            .states(&GROUP_HEADER_STATES)
            .hit()
            .focusable()
            .action(ElAction::Click)
            .semantics(Role::Button)
            .name_text(format!(
                "{} {header_meta} · {collapse_words}",
                group.bot_name
            ))
            .child(leaf("Bot identity", bot_chip).decorative())
            .child(
                text(&header_meta)
                    .named("Timeline group summary")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .fill()
                    .truncate(),
            )
            .child(collapse_cue)
    };

    let mut card = col("Timeline group card")
        .bg(Surface::Raised)
        .radius(Radius::XL)
        .child(header)
        .child(divider(Line::Divider));

    if let Some(filters) = filter_bar_tree(group, engine, row_inner) {
        card = card.child(filters).child(divider(Line::Divider));
    }

    let dot_size = Space::S1_5.px(Profile::Desktop);
    let row_face_size = IconSize::S.px(Profile::Desktop);
    let arrow_size = IconSize::XS.px(Profile::Desktop);
    let mut name_style = role::meta();
    name_style.weight = FontWeight::SemiBold;

    let visible = group.visible_entries();
    let has_more = group.has_more();
    for (idx, entry) in visible.iter().enumerate() {
        if idx > 0 {
            card = card.child(divider(Line::Divider));
        }
        let row_detail = if mixed_all {
            format!("{} · {}", entry.kind.row_label(group.lang), entry.detail)
        } else {
            entry.detail.clone()
        };
        let show_when = show_wide_extras && !entry.when.is_empty();
        let when_w = if show_when {
            engine.simple_layout(&entry.when, role::hint()).width()
        } else {
            0.0
        };
        let face_w = if multi_bot { row_face_size } else { 0.0 };
        let gap_count = 3.0 + f32::from(u8::from(show_when)) + f32::from(u8::from(multi_bot));
        let left_budget =
            (row_inner - dot_size - face_w - arrow_size - when_w - gap * gap_count).max(1.0);
        let name_nat = engine.simple_layout(&entry.title, name_style).width();
        let detail_nat = engine.simple_layout(&row_detail, role::meta()).width();
        let name_w = if name_nat + detail_nat <= left_budget {
            name_nat
        } else {
            name_nat.min((left_budget * 0.55).max(1.0))
        };

        let mut item = row("Timeline group row")
            .pad_x(Space::S3)
            .pad_y(Space::S1_5)
            .gap(Space::S2)
            .items_center()
            .id(entry_key(entry.card_id))
            .states(&GROUP_ROW_STATES)
            .hit()
            .focusable()
            .action(ElAction::Click)
            .semantics(Role::Button)
            .name_text(format!(
                "{} · {} · {}",
                entry.bot_name, entry.title, row_detail
            ))
            .child(leaf("Timeline status dot", StatusDotLeaf(entry.status)).decorative());
        if multi_bot {
            let face = faces.get(&entry.bot.as_uuid()).copied().unwrap_or_default();
            item = item.child(
                leaf(
                    "Bot identity",
                    chip::BotFaceLeaf::new(face, &entry.bot_name, row_face_size),
                )
                .decorative(),
            );
        }
        item = item
            .child(
                text(&entry.title)
                    .named("Timeline entry title")
                    .role(roles::META)
                    .ink(Ink::Primary)
                    .emphasis(true)
                    .w(Length::Runtime(name_w, "measured timeline entry title"))
                    .truncate(),
            )
            .child(
                text(&row_detail)
                    .named("Timeline entry detail")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .fill()
                    .truncate(),
            );
        if show_when {
            item = item.child(
                text(&entry.when)
                    .named("Timeline entry time")
                    .role(roles::HINT)
                    .ink(Ink::Hint),
            );
        }
        item = item.child(
            icon(koru_draw::icons::CARET_RIGHT, IconSize::XS)
                .decorative()
                .ink(Ink::Hint),
        );
        if idx + 1 == visible.len() && !has_more {
            item = item.radius_bottom(Radius::XL);
        }
        card = card.child(item);
    }

    if has_more {
        let more_label = group.more_label();
        card = card.child(divider(Line::Divider)).child(
            row("Show more entries")
                .pad_x(Space::S3)
                .pad_y(Space::S1_5)
                .radius_bottom(Radius::XL)
                .items_center()
                .id(group_more_key(group.id))
                .states(&GROUP_ROW_STATES)
                .hit()
                .focusable()
                .action(ElAction::Click)
                .semantics(Role::Button)
                .name_text(&more_label)
                .child(spacer())
                .child(
                    text(&more_label)
                        .named("Show more label")
                        .role(roles::META)
                        .ink(Ink::Accent)
                        .emphasis(true),
                )
                .child(spacer()),
        );
    }

    col("Bot message thread")
        .pad_x(Space::S3)
        .pad_y(Space::S1)
        .child(card)
}

pub(super) fn paint_group_border(frame: &Frame, canvas: &mut Scene, root: Affine) {
    for node in &frame.nodes {
        match node.name {
            "Timeline group pill" | "Timeline filter chip" if !node.state.focused => {
                let r = node.rect;
                let border = Line::Border.of(node.cx.palette());
                let shape = koru_draw::scene::rrect(
                    r.x + 0.5,
                    r.y + 0.5,
                    (r.w - 1.0).max(0.0),
                    (r.h - 1.0).max(0.0),
                    r.h * 0.5,
                );
                koru_draw::scene::stroke(canvas, root, border, koru_draw::theme::BORDER_W, &shape);
            }
            "Timeline group card" => {
                let r = node.rect;
                let border = Line::Border.of(node.cx.palette());
                let radius = Radius::XL.px(node.cx.profile, r.w, r.h);
                let shape = koru_draw::scene::rrect(
                    r.x + 0.5,
                    r.y + 0.5,
                    (r.w - 1.0).max(0.0),
                    (r.h - 1.0).max(0.0),
                    radius,
                );
                koru_draw::scene::stroke(canvas, root, border, koru_draw::theme::BORDER_W, &shape);
            }
            _ => {}
        }
    }
}

pub(super) fn tree(
    entry: &Row,
    engine: &mut TextEngine,
    faces: &HashMap<Uuid, u8>,
    width: f32,
) -> koru_draw::el::El {
    use koru_draw::el::{Key, Leaf, Length, Role, row, spacer, text};
    use koru_draw::theme::{Ink, Profile, Space, roles};
    let Some(Action::Timeline(bot, name, _)) = &entry.action else {
        unreachable!()
    };
    let label = if &entry.heading == name {
        entry.body.clone()
    } else {
        format!("{} · {}", entry.heading, entry.body)
    };
    let available = (width - 2. * Space::S3.px(Profile::Desktop)).max(1.);
    let id = Key::model(entry.id.as_u128(), "bot-thread");
    let chip = chip::BotChip::bounded(
        engine,
        faces.get(&bot.as_uuid()).copied().unwrap_or_default(),
        name,
        available * 0.4,
    )
    .with_hover_parent(id);
    let remaining = (available - chip.measure(None).0 - Space::S2.px(Profile::Desktop)).max(1.);
    let size = engine
        .simple_layout(&label, role::meta())
        .width()
        .min(remaining);
    row("Bot message thread")
        .pad_y(Space::S1)
        .child(spacer())
        .child(
            row("Timeline reference")
                .gap(Space::S2)
                .items_center()
                .child(koru_draw::el::leaf("Bot identity", chip).decorative())
                .child(
                    text(&label)
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .w(Length::Runtime(size, "measured timeline reference"))
                        .wrap(),
                )
                .id(id)
                .states(&THREAD_STATES)
                .hit()
                .focusable()
                .action(koru_draw::el::Action::Click)
                .semantics(Role::Button)
                .name_text(format!("{name} · {label}")),
        )
        .child(spacer())
}

#[cfg(test)]
mod tests;
