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

static GROUP_PILL_STATES: StateRecipe = StateRecipe {
    name: "Routine group pill",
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
    name: "Routine group header",
    base: Look::bg(Surface::Ground),
    selected: Look::NONE,
    hover: Look::bg(Surface::Chip),
    pressed: Look::bg(Surface::Chip),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

static GROUP_ROW_STATES: StateRecipe = StateRecipe {
    name: "Routine group row",
    base: Look::NONE,
    selected: Look::NONE,
    hover: Look::bg(Surface::Hover),
    pressed: Look::bg(Surface::Hover),
    selected_hover: Look::NONE,
    selected_pressed: Look::NONE,
    disabled: Look::NONE,
    focus: Some(Ring::Line(Line::Focus)),
};

pub(super) fn group_toggle_key(id: Uuid) -> Key {
    Key::model(id.as_u128(), "routine-group-toggle")
}

pub(super) fn group_more_key(id: Uuid) -> Key {
    Key::model(id.as_u128(), "routine-group-more")
}

pub(super) fn run_key(card_id: Uuid) -> Key {
    Key::model(card_id.as_u128(), "routine-group-run")
}

#[derive(Clone)]
pub(super) struct Run {
    pub card_id: Uuid,
    pub bot: koru_ai_core::bots::BotId,
    pub bot_name: String,
    pub thread: ChatId,
    pub routine_id: Uuid,
    pub routine_name: String,
    pub status: Status,
    pub detail: String,
    pub when: String,
}

#[derive(Clone)]
pub(super) struct Group {
    pub id: Uuid,
    pub bot: koru_ai_core::bots::BotId,
    pub bot_name: String,
    pub runs: Vec<Run>,
    pub expanded: bool,
    pub visible_limit: usize,
    pub lang: koru_i18n::Lang,
}

impl Group {
    pub(super) fn visible_count(&self) -> usize {
        if self.expanded {
            self.runs.len().min(self.visible_limit)
        } else {
            0
        }
    }

    pub(super) fn visible_runs(&self) -> &[Run] {
        &self.runs[..self.visible_count()]
    }

    pub(super) fn remaining_count(&self) -> usize {
        self.runs.len().saturating_sub(self.visible_count())
    }

    pub(super) fn has_more(&self) -> bool {
        self.expanded && self.remaining_count() > 0
    }

    pub(super) fn focus_stops(&self) -> usize {
        if self.expanded {
            1 + self.visible_count() + usize::from(self.has_more())
        } else {
            1
        }
    }

    pub(super) fn focus_key(&self, cursor: usize) -> Key {
        if !self.expanded || cursor == 0 {
            return group_toggle_key(self.id);
        }
        let visible = self.visible_count();
        if cursor <= visible {
            return run_key(self.runs[cursor - 1].card_id);
        }
        if self.has_more() {
            return group_more_key(self.id);
        }
        group_toggle_key(self.id)
    }

    pub(super) fn single_routine_name(&self) -> Option<&str> {
        let first = self.runs.first()?;
        if first.routine_name.is_empty() {
            return None;
        }
        self.runs
            .iter()
            .all(|run| run.routine_id == first.routine_id && run.routine_name == first.routine_name)
            .then_some(first.routine_name.as_str())
    }

    pub(super) fn done_count(&self) -> usize {
        self.runs
            .iter()
            .filter(|run| run.status == Status::Replied)
            .count()
    }

    pub(super) fn collapsed_copy(&self) -> (String, String) {
        let count = self.runs.len().to_string();
        let done = self.done_count();
        if let Some(name) = self.single_routine_name() {
            let mut detail = if done == self.runs.len() {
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
            if let Some(latest) = self
                .runs
                .last()
                .map(|r| r.when.as_str())
                .filter(|s| !s.is_empty())
            {
                detail.push_str(" · ");
                detail.push_str(latest);
            }
            return (name.to_owned(), detail);
        }

        let lead = koru_i18n::fill(t(self.lang, Words::BotsRoutineTimelineRuns), &[&count]);
        let mut counts: Vec<(Uuid, &str, usize, usize)> = Vec::new();
        for (index, run) in self.runs.iter().enumerate() {
            if let Some(entry) = counts
                .iter_mut()
                .find(|(id, name, _, _)| *id == run.routine_id && *name == run.routine_name)
            {
                entry.2 += 1;
            } else {
                counts.push((run.routine_id, run.routine_name.as_str(), 1, index));
            }
        }
        counts.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.3.cmp(&b.3)));
        let mut parts = Vec::new();
        for (_, name, n, _) in counts.iter().take(3) {
            if *n > 1 {
                parts.push(format!("{name} ({n})"));
            } else {
                parts.push((*name).to_owned());
            }
        }
        let mut breakdown = parts.join(", ");
        if counts.len() > 3 {
            breakdown.push_str(&format!(" +{}", counts.len() - 3));
        }
        (lead, format!("· {breakdown}"))
    }

    pub(super) fn more_label(&self) -> String {
        let step = self.remaining_count().min(PAGE_STEP);
        if step == 1 {
            t(self.lang, Words::BotsRoutineTimelineShowOneMore).to_owned()
        } else {
            let count = step.to_string();
            koru_i18n::fill(t(self.lang, Words::BotsRoutineTimelineShowMore), &[&count])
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
    stamp: Stamp,
    mut fetch: impl FnMut(Vec<ReferenceTarget>) -> Option<Vec<ReferenceSummary>>,
) -> Batch {
    if previous == Some(stamp) {
        return Batch {
            stamp: Some(stamp),
            unchanged: true,
            ..Default::default()
        };
    }
    let mut result = Batch {
        stamp: Some(stamp),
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

pub(super) fn collapsible_run(
    card: &wire::Card,
    summary: Option<&ReferenceSummary>,
    lang: koru_i18n::Lang,
    now_ms: i64,
) -> Option<Run> {
    let routine = card.routine.as_ref()?;
    let (Some(bot), Some(thread)) = (card.bot, card.thread) else {
        return None;
    };
    let summary = summary?;
    if !matches!(
        summary.status,
        Status::Replied | Status::Skipped | Status::Missed | Status::Stopped
    ) {
        return None;
    }
    let routine_name = summary
        .origin
        .as_ref()
        .map(|o| o.title_snapshot.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| (!summary.title.is_empty()).then_some(summary.title.as_str()))
        .or_else(|| (!card.title.is_empty()).then_some(card.title.as_str()))
        .unwrap_or_else(|| t(lang, Words::AssignRoutine))
        .to_owned();
    let when = if routine.at_ms > 0 {
        koru_i18n::time::relative_narrow(lang, routine.at_ms, now_ms)
    } else {
        String::new()
    };
    Some(Run {
        card_id: card.id,
        bot,
        bot_name: card.bot_name.clone(),
        thread,
        routine_id: routine.routine,
        routine_name,
        status: summary.status,
        detail: describe_detail(summary, lang),
        when,
    })
}

pub(super) fn collapse_runs(
    rows: &mut Vec<Row>,
    collapsible: &mut HashMap<Uuid, Run>,
    expanded: &HashMap<Uuid, usize>,
    lang: koru_i18n::Lang,
) {
    if collapsible.len() < 2 {
        return;
    }
    let input = std::mem::take(rows);
    let mut output = Vec::with_capacity(input.len());
    let mut streak: Vec<(Row, Run)> = Vec::new();

    let flush = |streak: &mut Vec<(Row, Run)>, output: &mut Vec<Row>| {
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
        let runs: Vec<Run> = streak.drain(..).map(|(_, run)| run).collect();
        let id = runs[0].card_id;
        let bot = runs[0].bot;
        let bot_name = runs[0].bot_name.clone();
        let visible_limit = runs
            .iter()
            .find_map(|run| expanded.get(&run.card_id).copied());
        let group = Group {
            id,
            bot,
            bot_name,
            runs,
            expanded: visible_limit.is_some(),
            visible_limit: visible_limit.unwrap_or(INITIAL_VISIBLE),
            lang,
        };
        let (lead, detail) = group.collapsed_copy();
        output.push(Row {
            id,
            heading: lead,
            body: detail,
            label: t(lang, Words::BotsChildOpenConversation).into(),
            action: Some(Action::RoutineGroup),
            before: first_before,
            after: first_after,
            top: f32::NAN,
            height: 0.0,
            targets: Vec::new(),
            replies: Vec::new(),
            routine: false,
            routine_group: Some(group),
            stalled: None,
            tile: None,
            handoff: None,
        });
    };

    for row in input {
        let next_run = matches!(row.action, Some(Action::Timeline(..)))
            .then(|| collapsible.remove(&row.id))
            .flatten();
        let same_streak = match (streak.last(), &next_run) {
            (Some((prev, prev_run)), Some(next_run)) => {
                prev.before == row.before && prev.after == row.after && prev_run.bot == next_run.bot
            }
            (None, Some(_)) => true,
            _ => false,
        };
        if same_streak {
            streak.push((row, next_run.expect("streak item has routine run")));
        } else {
            flush(&mut streak, &mut output);
            if let Some(run) = next_run {
                streak.push((row, run));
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
    let mut title = if routine {
        t(lang, Words::AssignRoutine).to_owned()
    } else if summary.is_some_and(|s| s.origin.is_some()) {
        t(lang, Words::AssignTimeline).to_owned()
    } else {
        card.bot_name.clone()
    };
    let subject = summary
        .and_then(|s| s.origin.as_ref())
        .map(|o| o.title_snapshot.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| summary.map(|s| s.title.as_str()).filter(|s| !s.is_empty()))
        .unwrap_or(&card.title);
    if !subject.is_empty() && subject != title {
        title.push_str(" › ");
        title.push_str(subject)
    }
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

fn collapsed_group_tree(
    group: &Group,
    engine: &mut TextEngine,
    faces: &HashMap<Uuid, u8>,
    width: f32,
) -> koru_draw::el::El {
    use koru_draw::el::{Action as ElAction, Length, Role, icon, leaf, row, spacer, text};
    let face = faces.get(&group.bot.as_uuid()).copied().unwrap_or_default();
    let (lead, detail) = group.collapsed_copy();
    let max_pill = (width - 2.0 * Space::S3.px(Profile::Desktop)).max(1.0);
    let pad_x = Space::S3.px(Profile::Desktop);
    let gap = Space::S1_5.px(Profile::Desktop);
    let face_size = IconSize::M.px(Profile::Desktop);
    let chevron_size = IconSize::XS.px(Profile::Desktop);

    let mut lead_style = role::meta();
    lead_style.weight = FontWeight::SemiBold;
    let lead_nat = engine.simple_layout(&lead, lead_style).width();
    let detail_nat = if detail.is_empty() {
        0.0
    } else {
        engine.simple_layout(&detail, role::meta()).width()
    };

    let missed_count = group
        .runs
        .iter()
        .filter(|r| r.status == Status::Missed)
        .count();
    let missed_label = (missed_count > 0).then(|| {
        let count_str = missed_count.to_string();
        koru_i18n::fill(t(group.lang, Words::BotsAllowanceOutMissed), &[&count_str])
    });
    let missed_w = missed_label.as_deref().map_or(0.0, |label| {
        engine.simple_layout(label, lead_style).width() + gap
    });

    let base_chrome = pad_x * 2.0 + face_size + chevron_size + gap * 2.0 + missed_w;
    let text_budget = (max_pill - base_chrome).max(1.0);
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
    let mut pill = row("Routine group pill")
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
        .name_text(format!("{} · {lead} {detail}", group.bot_name))
        .child(
            leaf(
                "Bot identity",
                chip::BotFaceLeaf::new(face, &group.bot_name, face_size),
            )
            .decorative(),
        )
        .child(
            text(&lead)
                .named("Routine group lead")
                .role(roles::META)
                .ink(Ink::Primary)
                .emphasis(true)
                .w(Length::Runtime(lead_w, "measured routine group lead"))
                .truncate(),
        );
    if show_detail {
        pill = pill.child(
            text(&detail)
                .named("Routine group breakdown")
                .role(roles::META)
                .ink(Ink::Secondary)
                .w(Length::Runtime(
                    detail_w,
                    "measured routine group breakdown",
                ))
                .truncate(),
        );
    }
    if let Some(missed) = missed_label {
        let w = engine.simple_layout(&missed, lead_style).width();
        pill = pill.child(
            text(missed)
                .named("Routine group missed badge")
                .role(roles::META)
                .ink(Ink::Notice)
                .emphasis(true)
                .w(Length::Runtime(w, "measured routine group missed badge"))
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

fn expanded_group_tree(
    group: &Group,
    engine: &mut TextEngine,
    faces: &HashMap<Uuid, u8>,
    width: f32,
) -> koru_draw::el::El {
    use koru_draw::el::{
        Action as ElAction, Length, Role, col, divider, icon, leaf, row, spacer, text,
    };
    let face = faces.get(&group.bot.as_uuid()).copied().unwrap_or_default();
    let card_w = (width - 2.0 * Space::S3.px(Profile::Desktop)).max(1.0);
    let row_inner = (card_w - 2.0 * Space::S3.px(Profile::Desktop)).max(1.0);
    let show_wide_extras = card_w >= 260.0;

    let count_str = group.runs.len().to_string();
    let runs_text = koru_i18n::fill(t(group.lang, Words::BotsRoutineTimelineRuns), &[&count_str]);
    let done = group.done_count();
    let header_meta = if done > 0 {
        let done_str = done.to_string();
        format!(
            "· {runs_text} · {}",
            koru_i18n::fill(
                t(group.lang, Words::BotsRoutineTimelineDoneCount),
                &[&done_str]
            )
        )
    } else {
        format!("· {runs_text}")
    };

    let collapse_key = group_toggle_key(group.id);
    let collapse_words = t(group.lang, Words::BotsRoutineTimelineCollapse);
    let bot_chip =
        chip::BotChip::bounded(engine, face, &group.bot_name, (row_inner * 0.4).max(24.0))
            .with_hover_parent(collapse_key);

    let mut collapse_cue = row("Collapse control").gap(Space::S1).items_center();
    if show_wide_extras {
        collapse_cue = collapse_cue.child(
            text(collapse_words)
                .named("Collapse label")
                .role(roles::HINT)
                .ink(Ink::Secondary),
        );
    }
    collapse_cue = collapse_cue.child(
        icon(koru_draw::icons::CARET_UP, IconSize::XS)
            .decorative()
            .ink(Ink::Secondary),
    );

    let header = row("Routine group header")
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
                .named("Routine group summary")
                .role(roles::META)
                .ink(Ink::Secondary)
                .fill()
                .truncate(),
        )
        .child(collapse_cue);

    let mut card = col("Routine group card")
        .bg(Surface::Raised)
        .radius(Radius::XL)
        .child(header)
        .child(divider(Line::Divider));

    let dot_size = Space::S1_5.px(Profile::Desktop);
    let gap = Space::S2.px(Profile::Desktop);
    let arrow_size = IconSize::XS.px(Profile::Desktop);
    let mut name_style = role::meta();
    name_style.weight = FontWeight::SemiBold;

    let visible = group.visible_runs();
    let has_more = group.has_more();
    for (idx, run) in visible.iter().enumerate() {
        if idx > 0 {
            card = card.child(divider(Line::Divider));
        }
        let show_when = show_wide_extras && !run.when.is_empty();
        let when_w = if show_when {
            engine.simple_layout(&run.when, role::hint()).width()
        } else {
            0.0
        };
        let gap_count = if show_when { 4.0 } else { 3.0 };
        let left_budget = (row_inner - dot_size - arrow_size - when_w - gap * gap_count).max(1.0);
        let name_nat = engine.simple_layout(&run.routine_name, name_style).width();
        let detail_nat = engine.simple_layout(&run.detail, role::meta()).width();
        let name_w = if name_nat + detail_nat <= left_budget {
            name_nat
        } else {
            name_nat.min((left_budget * 0.55).max(1.0))
        };

        let mut item = row("Routine group run")
            .pad_x(Space::S3)
            .pad_y(Space::S1_5)
            .gap(Space::S2)
            .items_center()
            .id(run_key(run.card_id))
            .states(&GROUP_ROW_STATES)
            .hit()
            .focusable()
            .action(ElAction::Click)
            .semantics(Role::Button)
            .name_text(format!(
                "{} · {} · {}",
                run.bot_name, run.routine_name, run.detail
            ))
            .child(leaf("Routine status dot", StatusDotLeaf(run.status)).decorative())
            .child(
                text(&run.routine_name)
                    .named("Routine name")
                    .role(roles::META)
                    .ink(Ink::Primary)
                    .emphasis(true)
                    .w(Length::Runtime(name_w, "measured routine name"))
                    .truncate(),
            )
            .child(
                text(&run.detail)
                    .named("Routine detail")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .fill()
                    .truncate(),
            );
        if show_when {
            item = item.child(
                text(&run.when)
                    .named("Routine time")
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
            row("Show more runs")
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
            "Routine group pill" if !node.state.focused => {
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
            "Routine group card" => {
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
