// SPDX-License-Identifier: MPL-2.0
//! Element layout for the Bot form. Mutable inputs are painted through the
//! frame's host callback, inside their measured inspector ancestry.
use crate::mainview::delegate::{
    modal::{Delegation, Hit, Phase},
    paint::{Piece, schedule_pieces},
};
use koru_ai_core::bots::BotId;
use koru_draw::{
    el::{self, El, Frame, FrameCx, Key, Length, Role, TextCache},
    geometry::Rect,
    scene,
    text::TextEngine,
    theme::{self, Space, metrics, roles},
};
use koru_i18n::{Key as Words, fill, t};
use koru_ui::{ActionButton, ActionStyle};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use vello::{Scene, kurbo::Affine};

const ROOT: Key = Key::surface("bot-routine-create", "panel");
const BODY: Key = Key::surface("bot-routine-create", "body");
/// Each form's accessibility ids are its instance plus a control's id
/// ([`control_key`]): its model and effort chips run to 400 and past
/// (2026-11-26), so instances keep 1024 apart.
const INSTANCE_STRIDE: u64 = 1024;
static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(INSTANCE_STRIDE);
pub(crate) struct Host {
    pub instance: u64,
    pub bot: BotId,
    pub tab: u64,
    pub name: String,
    pub uncertain: bool,
    /// Editing an existing Routine (its timing dialog's target is set):
    /// the form saves instead of creating.
    pub editing: bool,
    pub supported: bool,
    pub importance: super::Importance,
    pub save: super::Edit,
    /// **The models the Routine may run as** (Steven, 2026-11-26: "The user
    /// and the bot should be able to select the model and the effort the
    /// routine runs as"): the Bot's agent's current models, as its tab's
    /// catalog lists them when the form opens. Empty while the catalog is
    /// not read: the Routine then runs as the agent's defaults.
    pub models: Vec<RunModel>,
    /// The chosen model, by its place in `models`; `None` is the agent's
    /// default.
    pub run_model: Option<usize>,
    /// The chosen effort. Only a chosen model offers levels: the agent's
    /// default model states none Koru could check a level against.
    pub run_effort: Effort,
    pub(crate) picker: Option<Box<crate::bots::view::agent::AgentPopover>>,
    pub(crate) picker_anchor: Option<((f32, f32), Rect)>,
    cache: RefCell<TextCache>,
}

/// One model the form offers: its id, the words its chip reads, and the
/// efforts it takes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunModel {
    pub id: String,
    pub label: String,
    pub efforts: Vec<Effort>,
}

pub(crate) use koru_ai_ui::agent_catalog::config::effort::{Effort, Level};

/// An effort as the engine spells it; `None` for the agent's default.
pub(crate) fn effort_token(effort: Effort) -> Option<&'static str> {
    Some(match effort {
        Effort::Default => return None,
        Effort::Off => "off",
        Effort::On => "on",
        Effort::Level(Level::Minimal) => "minimal",
        Effort::Level(Level::Low) => "low",
        Effort::Level(Level::Medium) => "medium",
        Effort::Level(Level::High) => "high",
        Effort::Level(Level::XHigh) => "xhigh",
        Effort::Level(Level::Max) => "max",
    })
}

/// The effort a token names; anything else is the default.
pub(crate) fn effort_of(token: Option<&str>) -> Effort {
    match token {
        Some("off") => Effort::Off,
        Some("on") => Effort::On,
        Some("minimal") => Effort::Level(Level::Minimal),
        Some("low") => Effort::Level(Level::Low),
        Some("medium") => Effort::Level(Level::Medium),
        Some("high") => Effort::Level(Level::High),
        Some("xhigh") => Effort::Level(Level::XHigh),
        Some("max") => Effort::Level(Level::Max),
        _ => Effort::Default,
    }
}

impl Host {
    pub fn new(bot: BotId, tab: u64, name: String, uncertain: bool) -> Self {
        Self {
            instance: NEXT_INSTANCE.fetch_add(INSTANCE_STRIDE, Ordering::Relaxed),
            bot,
            tab,
            name,
            uncertain,
            editing: false,
            supported: false,
            importance: Default::default(),
            save: Default::default(),
            models: Vec::new(),
            run_model: None,
            run_effort: Effort::Default,
            picker: None,
            picker_anchor: None,
            cache: RefCell::default(),
        }
    }

    pub(crate) fn set_support(&mut self, supported: bool) -> bool {
        if supported == self.supported {
            return false;
        }
        self.supported = supported;
        // A removed and later restored choice has fresh accessible ids.
        self.instance = NEXT_INSTANCE.fetch_add(INSTANCE_STRIDE, Ordering::Relaxed);
        true
    }

    /// What the Routine runs as, as chosen.
    pub(crate) fn run(&self) -> koru_ai_core::bots::routines::RoutineRun {
        koru_ai_core::bots::routines::RoutineRun {
            model: self
                .run_model
                .and_then(|index| self.models.get(index))
                .map(|model| model.id.clone()),
            effort: effort_token(self.run_effort).map(str::to_owned),
        }
    }

    /// Show what a Routine runs as now: its model when the agent still
    /// lists it, and its effort when that model takes it. A model the agent
    /// no longer lists is offered as it is, so an edit keeps it.
    pub(crate) fn set_run(&mut self, run: &koru_ai_core::bots::routines::RoutineRun) {
        let awaiting_catalog = self.models.is_empty();
        self.run_model = run.model.as_ref().map(|id| {
            self.models
                .iter()
                .position(|model| &model.id == id)
                .unwrap_or_else(|| {
                    self.models.push(RunModel {
                        id: id.clone(),
                        label: id.clone(),
                        efforts: Vec::new(),
                    });
                    self.models.len() - 1
                })
        });
        let effort = effort_of(run.effort.as_deref());
        // Keep an existing setting when editing before the catalog arrives.
        self.run_effort =
            if (awaiting_catalog && self.run_model.is_some()) || self.efforts().contains(&effort) {
                effort
            } else {
                Effort::Default
            };
    }

    /// The efforts the chosen model takes; none for the agent's default.
    pub(crate) fn efforts(&self) -> Vec<Effort> {
        self.run_model
            .and_then(|index| self.models.get(index))
            .map(|model| model.efforts.clone())
            .unwrap_or_default()
    }

    /// Choose the model at `index` of the chips: 0 is *Default*. An effort
    /// the new model does not take goes back to its default.
    pub(crate) fn choose_model(&mut self, index: usize) -> bool {
        let chosen = index.checked_sub(1).filter(|i| *i < self.models.len());
        if index > self.models.len() || chosen == self.run_model {
            return false;
        }
        self.run_model = chosen;
        if !self.efforts().contains(&self.run_effort) {
            self.run_effort = Effort::Default;
        }
        true
    }

    /// Choose the effort at `index` of the chips: 0 is *Default*.
    pub(crate) fn choose_effort(&mut self, index: usize) -> bool {
        let effort = match index {
            0 => Effort::Default,
            other => match self.efforts().get(other - 1) {
                Some(effort) => *effort,
                None => return false,
            },
        };
        let changed = effort != self.run_effort;
        self.run_effort = effort;
        changed
    }

    pub(crate) fn open_picker(&mut self) {
        self.picker_anchor = None;
        self.picker = Some(crate::bots::BotView::new_popover());
    }

    fn shows_run_picker(&self) -> bool {
        !self.models.is_empty() && !self.uncertain
    }

    /// The shared picker owns keyboard navigation. Expose the individual
    /// choices for accessibility only while it is open.
    pub(crate) fn run_controls(&self) -> Vec<Hit> {
        let mut controls = Vec::new();
        if self.supported {
            controls.extend(koru_ai_ui::importance::LEVELS.map(Hit::Importance));
        }
        if !self.shows_run_picker() {
            return controls;
        }
        controls.push(Hit::RunPicker);
        if self.picker.is_none() {
            return controls;
        }
        controls.extend((0..=self.models.len()).map(Hit::RunModel));
        let efforts = self.efforts();
        if !efforts.is_empty() {
            controls.extend((0..=efforts.len()).map(Hit::RunEffort));
        }
        controls
    }
}
/// How a line of the form's own words reads.
#[derive(Clone, Copy, PartialEq)]
enum Style {
    Title,
    Subtitle,
    Label,
    Hint,
}
impl Style {
    fn role(self) -> koru_draw::theme::TextRole {
        match self {
            Self::Title => roles::POPOVER_HEADING,
            Self::Subtitle | Self::Label => roles::UI,
            Self::Hint => roles::META,
        }
    }
    fn dim(self) -> bool {
        matches!(self, Self::Subtitle | Self::Hint)
    }
}
enum Paint {
    Choice(Hit, bool),
    Field(Hit, Words, bool),
    Objective,
    Button(Hit, String, ActionStyle),
    Chip(Hit, String, bool),
}
impl Paint {
    fn hit(&self) -> Option<Hit> {
        match self {
            Self::Field(hit, ..) | Self::Button(hit, ..) | Self::Chip(hit, ..) => Some(*hit),
            Self::Choice(hit, _) => Some(*hit),
            Self::Objective => Some(Hit::Objective),
        }
    }
}
struct Form {
    tree: El,
    frame: Frame,
    paint: Vec<(Key, Paint)>,
}
pub(crate) fn control_key(hit: Hit) -> Key {
    let id = match hit {
        Hit::ScheduleName => 1,
        Hit::Objective => 2,
        Hit::ScheduleHourly => 3,
        Hit::ScheduleDaily => 4,
        Hit::ScheduleWeekly => 5,
        Hit::ScheduleMonthly => 6,
        Hit::ScheduleWeekday(day) => 20 + day as u128,
        Hit::ScheduleTime => 7,
        Hit::ScheduleDay => 8,
        Hit::ScheduleAdvanced => 9,
        Hit::ScheduleFloating => 10,
        Hit::ScheduleZoned => 11,
        Hit::ScheduleZone => 12,
        Hit::Cancel => 13,
        Hit::Submit => 14,
        Hit::Close => 15,
        Hit::Retry => 16,
        Hit::ScheduleCustom => 17,
        Hit::RunPicker => 18,
        Hit::RunModel(index) => 100 + (index as u128).min(299),
        Hit::RunEffort(index) => 400 + (index as u128).min(99),
        Hit::Importance(level) => 500 + level as u128,
        _ => unreachable!("only routine form controls"),
    };
    Key::model(id, "routine-form-control")
}
pub(crate) struct Control {
    pub hit: Hit,
    pub label: String,
    pub bounds: Option<Rect>,
    pub value: Option<String>,
    pub enabled: bool,
    pub selected: Option<bool>,
}
pub(crate) fn published(
    engine: &mut TextEngine,
    modal: &Delegation,
    viewport: (f32, f32),
) -> Vec<Control> {
    let form = form(engine, modal, viewport);
    let mut controls: Vec<_> = form
        .paint
        .iter()
        .filter_map(|(key, part)| {
            let hit = part.hit()?;
            let node = form.frame.node(*key)?;
            let label = match node.label.as_ref()? {
                el::Name::Text(value) => value.clone(),
                el::Name::Key(words) => t(crate::format::lang(), *words).into(),
            };
            let value = match hit {
                Hit::ScheduleName => Some(modal.schedule_name.value()),
                Hit::Objective => Some(modal.objective.value()),
                Hit::ScheduleTime => Some(modal.repeat.time.value()),
                Hit::ScheduleDay => Some(modal.repeat.day.value()),
                Hit::ScheduleAdvanced => Some(modal.repeat.advanced.value()),
                Hit::ScheduleZone => Some(modal.repeat.zone.value()),
                _ => None,
            };
            Some(Control {
                hit,
                label,
                bounds: node.hit_region().filter(|r| r.w > 0.0 && r.h > 0.0),
                value,
                enabled: !node.disabled,
                selected: match part {
                    Paint::Choice(_, selected) | Paint::Chip(_, _, selected) => Some(*selected),
                    _ => None,
                },
            })
        })
        .collect();
    if let Some(host) = modal
        .routine_creation
        .as_ref()
        .filter(|host| host.picker.is_some())
    {
        let lang = crate::format::lang();
        for hit in host.run_controls() {
            let (label, selected) = match hit {
                Hit::RunModel(index) => (
                    index
                        .checked_sub(1)
                        .map(|i| host.models[i].label.clone())
                        .unwrap_or_else(|| t(lang, Words::AiModelAgentDefault).into()),
                    host.run_model == index.checked_sub(1),
                ),
                Hit::RunEffort(index) => {
                    let level = index
                        .checked_sub(1)
                        .map(|i| host.efforts()[i])
                        .unwrap_or(Effort::Default);
                    (
                        koru_ai_ui::agent_catalog::config::effort::word(lang, level),
                        level == host.run_effort,
                    )
                }
                _ => continue,
            };
            controls.push(Control {
                hit,
                label,
                selected: Some(selected),
                bounds: None,
                value: None,
                enabled: true,
            });
        }
    }
    controls
}
fn content(engine: &mut TextEngine, modal: &Delegation, width: f32) -> (El, Vec<(Key, Paint)>) {
    let host = modal.routine_creation.as_ref().unwrap();
    let lang = crate::format::lang();
    let controls = modal.controls();
    let mut tree = el::col("Routine form contents")
        .pad(Space::S4)
        .gap(Space::S2);
    let mut paint: Vec<(Key, Paint)> = Vec::new();
    let mut index = 0u128;
    let gap = Space::S2.px(theme::Profile::default());
    // Words of the form's own: measured as they are painted.
    let mut words = |_paint: &mut Vec<(Key, Paint)>, value: String, style: Style| {
        index += 1;
        let key = Key::model(index, "routine-form-label");
        let element = el::text(value).role(style.role()).wrap().id(key);
        if style.dim() {
            element.ink(theme::Ink::Secondary)
        } else {
            element
        }
    };
    // A control: its key, its accessible name and role, enabled or not.
    let control = |hit: Hit, element: El, label: String| -> El {
        let enabled = controls.contains(&hit);
        element
            .id(control_key(hit))
            .hit()
            .focusable()
            .disabled(!enabled)
            .name_text(label)
            .semantics(
                if matches!(
                    hit,
                    Hit::Objective
                        | Hit::ScheduleName
                        | Hit::ScheduleTime
                        | Hit::ScheduleDay
                        | Hit::ScheduleAdvanced
                ) {
                    Role::TextInput
                } else {
                    Role::Button
                },
            )
    };
    let chip_w = |engine: &mut TextEngine, label: &str| {
        ActionButton::new(label, ActionStyle::Secondary, None)
            .width(engine)
            .min(width)
    };
    // Chips wrap as whole words across rows.
    let chips = |engine: &mut TextEngine,
                 items: Vec<(Hit, String, bool)>,
                 paint: &mut Vec<(Key, Paint)>| {
        let mut rows = el::col("Routine choices").gap(Space::S2);
        let mut line = el::row("Routine choice row").gap(Space::S2);
        let mut used = 0.0;
        let mut any = false;
        for (hit, label, selected) in items {
            let w = chip_w(engine, &label);
            if any && used + gap + w > width {
                rows = rows.child(line);
                line = el::row("Routine choice row").gap(Space::S2);
                used = 0.0;
            }
            used += if used == 0.0 { w } else { gap + w };
            any = true;
            line = line.child(control(
                hit,
                el::col("Routine choice")
                    .h(metrics::BUTTON_MIN)
                    .w(Length::Runtime(w, "measured choice label")),
                label.clone(),
            ));
            paint.push((control_key(hit), Paint::Chip(hit, label, selected)));
        }
        if any {
            rows = rows.child(line);
        }
        rows
    };

    let title = if host.editing {
        fill(
            t(lang, Words::BotsRoutineEditTitle),
            &[&modal.schedule_name.value()],
        )
    } else {
        fill(t(lang, Words::BotsRoutineCreateTitle), &[&host.name])
    };
    tree = tree.child(
        el::col("Routine form heading")
            .gap(Space::S0_5)
            .child(words(&mut paint, title, Style::Title))
            .child(words(
                &mut paint,
                fill(t(lang, Words::BotsRoutineCreateSubtitle), &[&host.name]),
                Style::Subtitle,
            )),
    );
    if let Phase::Editing {
        problem: Some(problem),
    } = modal.phase
    {
        tree = tree.child(words(&mut paint, t(lang, problem).into(), Style::Label));
    }
    // The schedule editor's own pieces, relabelled as the design reads, and
    // without its time basis (this form keeps to the device's time). Its
    // cron field is this form's *Advanced*, after Monthly: chosen, it stands
    // in for the days and the time (2026-11-24: "allow the user to enter the
    // cron string, say advanced").
    let advanced = modal.repeat.advanced_shown();
    let mut recurrence = Vec::new();
    schedule_pieces(engine, modal, lang, 0.0, width, &mut 0.0, &mut recurrence);
    let summary = match recurrence.last() {
        Some(Piece::Guidance { text, .. }) => Some(text.clone()),
        _ => None,
    };
    let cut = recurrence
        .iter()
        .position(|piece| matches!(piece, Piece::Label(Words::DelegateScheduleAdvanced)))
        .unwrap_or(recurrence.len());
    recurrence.truncate(cut);
    let mut pending_chips: Vec<(Hit, String, bool)> = Vec::new();
    // Past the frequencies, with *Advanced* chosen, the picker's days and
    // time give way to the cron field.
    let mut past_frequencies = false;
    let flush = |tree: El,
                 pending: &mut Vec<(Hit, String, bool)>,
                 paint: &mut Vec<(Key, Paint)>,
                 engine: &mut TextEngine| {
        if pending.is_empty() {
            tree
        } else {
            tree.child(chips(engine, std::mem::take(pending), paint))
        }
    };
    for piece in recurrence {
        if advanced && past_frequencies {
            continue;
        }
        match piece {
            Piece::Chip {
                hit,
                label,
                selected,
                ..
            } => {
                let frequency = matches!(
                    hit,
                    Hit::ScheduleHourly
                        | Hit::ScheduleDaily
                        | Hit::ScheduleWeekly
                        | Hit::ScheduleMonthly
                );
                pending_chips.push((hit, label, selected && !(frequency && advanced)));
                if hit == Hit::ScheduleMonthly {
                    pending_chips.push((
                        Hit::ScheduleCustom,
                        t(lang, Words::BotsRoutineAdvanced).to_owned(),
                        advanced,
                    ));
                    past_frequencies = true;
                }
            }
            other => {
                tree = flush(tree, &mut pending_chips, &mut paint, engine);
                match other {
                    Piece::Label(label) => {
                        let label = match label {
                            Words::DelegateScheduleLabel => Words::BotsRoutineWhen,
                            Words::DelegateScheduleTime => Words::BotsRoutineAt,
                            other => other,
                        };
                        tree = tree.child(words(&mut paint, t(lang, label).into(), Style::Label));
                    }
                    Piece::Guidance { text, .. } | Piece::Dim(text) => {
                        tree = tree.child(words(&mut paint, text, Style::Hint));
                    }
                    Piece::Field {
                        hit,
                        placeholder,
                        invalid,
                        ..
                    } => {
                        let label = t(lang, placeholder).to_owned();
                        tree = tree.child(control(
                            hit,
                            el::col("Routine field").h(metrics::BUTTON_MIN),
                            label,
                        ));
                        paint.push((control_key(hit), Paint::Field(hit, placeholder, invalid)));
                        if hit == Hit::ScheduleName {
                            let task = fill(t(lang, Words::BotsRoutineCreateTask), &[&host.name]);
                            tree = tree.child(words(&mut paint, task.clone(), Style::Label));
                            tree = tree.child(control(
                                Hit::Objective,
                                el::col("Routine task input").h(Length::Runtime(
                                    metrics::BUTTON_MIN.value * 3.0,
                                    "three form rows",
                                )),
                                task,
                            ));
                            paint.push((control_key(Hit::Objective), Paint::Objective));
                            tree = tree.child(words(
                                &mut paint,
                                fill(t(lang, Words::BotsRoutineTaskHint), &[&host.name]),
                                Style::Hint,
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    tree = flush(tree, &mut pending_chips, &mut paint, engine);
    if advanced {
        let invalid = !modal.repeat.advanced_valid;
        tree = tree.child(control(
            Hit::ScheduleAdvanced,
            el::col("Routine cron").h(metrics::BUTTON_MIN),
            t(lang, Words::DelegateScheduleAdvanced).to_owned(),
        ));
        paint.push((
            control_key(Hit::ScheduleAdvanced),
            Paint::Field(
                Hit::ScheduleAdvanced,
                Words::DelegateScheduleAdvancedPlaceholder,
                invalid,
            ),
        ));
        tree = tree.child(words(
            &mut paint,
            t(lang, Words::BotsRoutineCronFields).into(),
            Style::Hint,
        ));
        if invalid {
            tree = tree.child(words(
                &mut paint,
                t(lang, Words::DelegateScheduleAdvancedInvalid).into(),
                Style::Label,
            ));
        }
    }
    // What the rule says, unless the cron being written says nothing yet.
    if let Some(summary) = summary.filter(|_| modal.repeat.advanced_valid) {
        tree = tree.child(words(&mut paint, summary, Style::Hint));
    }
    if host.supported {
        tree = tree.child(words(
            &mut paint,
            t(lang, Words::ImportancePrompt).into(),
            Style::Label,
        ));
        for level in koru_ai_ui::importance::LEVELS {
            let hit = Hit::Importance(level);
            let selected = host.importance == level;
            let (option, label) = koru_ai_ui::importance::option(
                lang,
                level,
                selected,
                modal.focused() == Some(hit),
                modal.hover == Some(hit),
                false,
            );
            tree = tree.child(control(hit, option, label));
            paint.push((control_key(hit), Paint::Choice(hit, selected)));
        }
    }
    if let Some(key) = host.save.error {
        tree = tree.child(words(&mut paint, t(lang, key).into(), Style::Label));
    }
    // **What it runs as** (Steven, 2026-11-26: "The user and the bot should
    // be able to select the model and the effort the routine runs as"): the
    // Bot's agent's models, then the chosen one's efforts. Absent while the
    // agent's catalog is not read; the Routine then runs as its defaults.
    // Model and effort are chosen together, as in the conversation composer.
    if host.shows_run_picker() {
        use koru_ai_ui::agent_catalog::config::effort;
        tree = tree.child(words(
            &mut paint,
            t(lang, Words::DelegateModelLabel).into(),
            Style::Label,
        ));
        let name = host
            .run_model
            .and_then(|index| host.models.get(index))
            .map(|m| m.label.as_str())
            .unwrap_or_else(|| t(lang, Words::AiModelAgentDefault));
        let label = if host.efforts().is_empty() {
            format!("{name}  ▾")
        } else {
            format!("{name} · {}  ▾", effort::word(lang, host.run_effort))
        };
        tree = tree.child(chips(
            engine,
            vec![(Hit::RunPicker, label, host.picker.is_some())],
            &mut paint,
        ));
    }
    // The footer: the queue's promise, then Cancel and the primary action.
    let cancel = t(lang, Words::DelegateCancel).to_owned();
    let submit = t(
        lang,
        if host.uncertain || host.save.failed() {
            Words::TerminalRetry
        } else if host.editing {
            Words::BotsRoutineSave
        } else {
            Words::BotsRoutineCreate
        },
    )
    .to_owned();
    let button_w = |engine: &mut TextEngine, label: &str, style| {
        ActionButton::new(label, style, None).width(engine)
    };
    let cancel_w = button_w(engine, &cancel, ActionStyle::Ghost);
    let submit_w = button_w(engine, &submit, ActionStyle::Primary);
    let note = words(
        &mut paint,
        t(lang, Words::BotsRoutineQueueNote).into(),
        Style::Hint,
    )
    .fill();
    tree = tree.child(
        el::row("Routine form footer")
            .gap(Space::S2)
            .items_center()
            .pad_top(Space::S2)
            .child(note)
            .child(control(
                Hit::Cancel,
                el::col("Routine form action")
                    .h(metrics::BUTTON_MIN)
                    .w(Length::Runtime(cancel_w, "measured action")),
                cancel.clone(),
            ))
            .child(control(
                Hit::Submit,
                el::col("Routine form action")
                    .h(metrics::BUTTON_MIN)
                    .w(Length::Runtime(submit_w, "measured action")),
                submit.clone(),
            )),
    );
    paint.push((
        control_key(Hit::Cancel),
        Paint::Button(Hit::Cancel, cancel, ActionStyle::Ghost),
    ));
    paint.push((
        control_key(Hit::Submit),
        Paint::Button(Hit::Submit, submit, ActionStyle::Primary),
    ));
    (tree, paint)
}
fn form(engine: &mut TextEngine, modal: &Delegation, viewport: (f32, f32)) -> Form {
    let host = modal.routine_creation.as_ref().unwrap();
    let pad = Space::S4.px(theme::Profile::default());
    let width = (viewport.0 - pad * 2.0).max(1.0).min(480.0);
    let (contents, paint) = content(
        engine,
        modal,
        (width - pad * 2.0 - theme::SCROLLBAR_GUTTER_W).max(1.0),
    );
    let mut cache = host.cache.borrow_mut();
    let measured = contents.layout(
        engine,
        &mut cache,
        Rect::new(0.0, 0.0, width, 100_000.0),
        FrameCx::root(),
    );
    let natural = measured
        .nodes
        .iter()
        .skip(1)
        .map(|node| node.rect.y + node.rect.h)
        .fold(0.0_f32, f32::max)
        + pad;
    let height = natural.min((viewport.1 - pad * 2.0).max(1.0));
    let rect = Rect::new(
        (viewport.0 - width) * 0.5,
        (viewport.1 - height) * 0.5,
        width,
        height,
    );
    let tree = el::col("New Bot routine").id(ROOT).child(
        el::scroll_y("Routine form scroll")
            .id(BODY)
            .fill()
            .offset(modal.scroll)
            .scrollbar()
            .child(contents),
    );
    let frame = tree.layout(engine, &mut cache, rect, FrameCx::root());
    Form { tree, frame, paint }
}
pub(crate) fn panel(engine: &mut TextEngine, modal: &Delegation, viewport: (f32, f32)) -> Rect {
    form(engine, modal, viewport).frame.node(ROOT).unwrap().rect
}
pub(crate) fn layout(
    engine: &mut TextEngine,
    modal: &Delegation,
    viewport: (f32, f32),
) -> Vec<(Hit, Rect)> {
    let form = form(engine, modal, viewport);
    let controls = modal.controls();
    form.paint
        .iter()
        .filter_map(|(key, part)| {
            let hit = part.hit()?;
            let node = form.frame.node(*key)?;
            controls.contains(&hit).then_some((hit, node.rect))
        })
        .collect()
}
pub(crate) fn scrollbar(
    engine: &mut TextEngine,
    modal: &Delegation,
    viewport: (f32, f32),
) -> Option<koru_ui::scrollbar::ScrollbarGeom> {
    form(engine, modal, viewport).frame.node(BODY)?.scrollbar
}
pub(crate) fn scroll_by(
    engine: &mut TextEngine,
    modal: &mut Delegation,
    viewport: (f32, f32),
    delta: f32,
) {
    let form = form(engine, modal, viewport);
    let node = form.frame.node(BODY).unwrap();
    let max = node
        .scroll
        .zip(node.viewport)
        .map_or(0.0, |((extent, _), view)| (extent - view.h).max(0.0));
    modal.scroll = (modal.scroll + delta).clamp(0.0, max);
}
pub(crate) fn reveal_focus(engine: &mut TextEngine, modal: &mut Delegation, viewport: (f32, f32)) {
    let rect = panel(engine, modal, viewport);
    if let Some((_, target)) = layout(engine, modal, viewport)
        .into_iter()
        .find(|(hit, _)| Some(*hit) == modal.focused())
    {
        let delta = if target.y < rect.y {
            target.y - rect.y
        } else {
            (target.y + target.h - rect.y - rect.h).max(0.0)
        };
        scroll_by(engine, modal, viewport, delta);
    }
}
pub(crate) fn draw(
    modal: &mut Delegation,
    canvas: &mut Scene,
    root: Affine,
    engine: &mut TextEngine,
    viewport: (f32, f32),
) {
    let form = form(engine, modal, viewport);
    let focus = modal.focused();
    let controls = modal.controls();
    form.frame.paint_with_host(
        &form.tree,
        canvas,
        root,
        engine,
        |node, canvas, root, engine| {
            let r = node.rect;
            if node.key == Some(ROOT) {
                scene::floating_panel(
                    canvas,
                    root,
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    &scene::Panel::popover(10.0),
                );
            }
            if node.key == Some(BODY)
                && let Some(geom) = node.scrollbar
            {
                koru_ui::scrollbar::draw(canvas, root, geom, modal.scrollbar_drag.is_some());
            }
            let Some((_, part)) = form.paint.iter().find(|(key, _)| Some(*key) == node.key) else {
                return;
            };
            match part {
                Paint::Choice(..) => {}
                Paint::Field(hit, placeholder, invalid) => {
                    let field = match hit {
                        Hit::ScheduleName => &mut modal.schedule_name,
                        Hit::ScheduleTime => &mut modal.repeat.time,
                        Hit::ScheduleDay => &mut modal.repeat.day,
                        Hit::ScheduleAdvanced => &mut modal.repeat.advanced,
                        Hit::ScheduleZone => &mut modal.repeat.zone,
                        _ => unreachable!(),
                    };
                    let focused = focus == Some(*hit);
                    let style = koru_ui::text_input::InputStyle::form(focused);
                    koru_ui::text_input::draw_text_input(
                        canvas,
                        root,
                        field,
                        engine,
                        r,
                        if *invalid { style.invalid() } else { style },
                        Some(t(crate::format::lang(), *placeholder)),
                        focused,
                        0.0,
                    );
                }
                Paint::Objective => {
                    let focused = focus == Some(Hit::Objective);
                    modal.objective.draw_in(
                        canvas,
                        root,
                        engine,
                        r,
                        None,
                        focused,
                        koru_ui::text_input::InputStyle::form(focused),
                    )
                }
                Paint::Button(hit, label, style) => {
                    let button = ActionButton::new(label, *style, None);
                    if controls.contains(hit) {
                        button.draw_focused(
                            canvas,
                            root,
                            engine,
                            r,
                            modal.hover == Some(*hit),
                            focus == Some(*hit),
                        );
                    } else {
                        button.draw_disabled_led(canvas, root, engine, r, None);
                    }
                }
                Paint::Chip(hit, label, selected) => {
                    ActionButton::new(
                        label,
                        if *selected {
                            ActionStyle::Primary
                        } else {
                            ActionStyle::Secondary
                        },
                        None,
                    )
                    .draw_focused(
                        canvas,
                        root,
                        engine,
                        r,
                        modal.hover == Some(*hit),
                        focus == Some(*hit),
                    );
                }
            }
        },
    );
}
