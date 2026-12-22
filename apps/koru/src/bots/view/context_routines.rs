// SPDX-License-Identifier: MPL-2.0
//! Routine content in the existing context frame. No second surface or reader.
//!
//! Each routine opens its schedule, run and edit actions, and history.
//! Its title menu holds metrics, access and deletion.
//! The switch shows the state the owner last confirmed and nothing else: a
//! control on its way is said in words beside it and cannot be pressed.
use super::{BotView, context_library::Surface, controls::ToggleLeaf};
use crate::bots::routines::{Routines, control};
use koru_ai_core::{
    ChatId,
    bots::{BotAccess, routines::*},
};
use koru_delegate_core::ScheduleId;
use koru_delegate_schedule::ScheduleState;
use koru_draw::{
    el::{El, Key, Role, col, leaf, row, text},
    text::TextEngine,
    theme::{Ink, Space, roles},
};
use koru_i18n::{Key as Words, Lang, fill, t};
use std::rc::Rc;

pub(crate) mod detail;

const SURFACE: &str = "bot-context-routines";
pub(crate) const REFRESH: Key = Key::surface(SURFACE, "refresh");
pub(crate) const ADD: Key = Key::surface(SURFACE, "add");
pub(crate) const BACK: Key = Key::surface(SURFACE, "back");
pub(crate) const RETRY_CONTROL: Key = Key::surface(SURFACE, "retry-control");
pub(crate) fn details_key(schedule: ScheduleId) -> Key {
    Key::model(schedule.as_uuid().as_u128(), "routine-details")
}
/// A Routine's switch: Enable while it is paused, Pause while it is on.
pub(crate) fn toggle_key(schedule: ScheduleId) -> Key {
    Key::model(schedule.as_uuid().as_u128(), "routine-toggle")
}
/// What a Routine's page asked the window for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum RoutineAsk {
    Delete,
    /// One of the Bot's seen lists, to open as a note.
    Seen,
}
/// One of the Bot's seen lists, under its Routines (2026-11-25).
pub(crate) fn seen_key(list: &str) -> Key {
    // A list is known by its name; FNV-1a gives the key a stable number.
    let mut hash: u128 = 0x6c62272e07bb014262b821756295c58d;
    for byte in list.bytes() {
        hash ^= u128::from(byte);
        hash = hash.wrapping_mul(0x0000000001000000000000000000013b);
    }
    Key::model(hash, "seen-list")
}
pub(crate) fn menu_key(schedule: ScheduleId) -> Key {
    Key::model(schedule.as_uuid().as_u128(), "routine-menu")
}
pub(crate) fn test_key(schedule: ScheduleId) -> Key {
    Key::model(schedule.as_uuid().as_u128(), "routine-test")
}
/// The conversation of the Run that waits for the person's decision.
pub(crate) fn decide_key(schedule: ScheduleId) -> Key {
    Key::model(schedule.as_uuid().as_u128(), "routine-decide")
}

/// What the window knows of the Bot's conversations at work now, from the
/// roster's activity read: nothing is asked to learn it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Activity {
    /// Conversations waiting for the person (an approval, a decision).
    pub needs_you: Vec<uuid::Uuid>,
    pub running: Vec<uuid::Uuid>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Data {
    pub revision: u64,
    page: Option<Rc<BotRoutineListPage>>,
    loading: bool,
    stale: bool,
    notice: Option<Words>,
    expanded: Option<ScheduleId>,
    showing_access: bool,
    detail: crate::bots::routines::detail::Data,
    controls: control::Data,
    activity: Activity,
    /// The Bot's home workspace, by the name the window's catalog gives it.
    home: Option<String>,
    /// Whether the selected Routine's timing may be edited now.
    timing: bool,
    access_changeable: bool,
    creatable: bool,
    /// The Bot's seen lists: name and how many items.
    seen: Vec<(String, u64)>,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    /// A seen list: the window opens it as a note.
    Seen(String),
    Add,
    All,
    RetryControl,
    Refresh,
    RefreshDetail,
    Details(ScheduleId),
    Menu(ScheduleId),
    AccessPage(ScheduleId, bool),
    Open(ChatId),
    Review(uuid::Uuid),
    /// The row's switch.
    Toggle(ScheduleId),
    Test(ScheduleId),
    /// *Delete* on its page: the window asks first.
    Delete(ScheduleId),
    Metrics(ScheduleId),
    /// Open the conversation whose Run waits for a decision.
    Decide(ChatId),
    EditTiming,
    ChangeAccess,
    ChooseAccess(BotAccess),
    SaveAccess,
    CancelAccess,
    OlderHistory,
}

/// One row's Routine, as the list read confirmed it.
struct Live<'a> {
    name: &'a str,
    state: &'a ScheduleState,
}
fn live(item: &BotRoutineListItem) -> Option<Live<'_>> {
    match &item.live {
        BotRoutineLiveObservation::Current { name, state, .. } => Some(Live {
            name: name.as_str(),
            state,
        }),
        _ => None,
    }
}
/// Whether the row has a switch: only a Routine that is on or paused.
fn switchable(item: &BotRoutineListItem) -> Option<bool> {
    match live(item)?.state {
        ScheduleState::Active { .. } => Some(true),
        ScheduleState::Paused { .. } => Some(false),
        _ => None,
    }
}
fn conversations(item: &BotRoutineListItem) -> impl Iterator<Item = uuid::Uuid> + '_ {
    let items = match &item.local_conversations {
        BotRoutineLocalConversations::Available { items, .. } => items.as_slice(),
        _ => &[],
    };
    items
        .iter()
        .filter(|row| row.conversation == BotRoutineConversationVisibility::Available)
        .map(|row| row.chat_id)
}

impl Data {
    /// The conversation of `item` that waits for the person, if one does.
    fn deciding(&self, item: &BotRoutineListItem) -> Option<uuid::Uuid> {
        conversations(item).find(|chat| self.activity.needs_you.contains(chat))
    }
    fn running(&self, item: &BotRoutineListItem) -> bool {
        conversations(item).any(|chat| self.activity.running.contains(&chat))
    }
    /// Whether a new control may be pressed: the list is fresh and nothing
    /// is with the owner.
    fn controllable(&self) -> bool {
        !self.loading && !self.stale && !self.controls.busy()
    }
    fn test_enabled(&self, item: &BotRoutineListItem) -> bool {
        self.controllable() && switchable(item).is_some()
    }
    /// **A switch's state for assistive technology**: on or off, as last
    /// confirmed. `None` for a key that is not a switch.
    pub(crate) fn switch_state(&self, key: Key) -> Option<bool> {
        self.page.as_ref()?.items.iter().find_map(|item| {
            (toggle_key(item.schedule_id) == key)
                .then(|| switchable(item))
                .flatten()
        })
    }
    fn item_keys(&self, item: &BotRoutineListItem, enabled_only: bool) -> Vec<Key> {
        let mut keys = Vec::new();
        let id = item.schedule_id;
        if self.showing_access || self.expanded.is_some_and(|selected| selected != id) {
            return keys;
        }
        if self.expanded.is_none()
            && switchable(item).is_some()
            && (!enabled_only || self.controllable())
        {
            keys.push(toggle_key(id));
        }
        if self.expanded == Some(id) {
            keys.push(menu_key(id));
        }
        if self.expanded == Some(id)
            && switchable(item).is_some()
            && (!enabled_only || self.test_enabled(item))
        {
            keys.push(test_key(id));
        }
        if self.deciding(item).is_some() && (!enabled_only || (!self.loading && !self.stale)) {
            keys.push(decide_key(id));
        }
        if self.expanded.is_none() {
            keys.push(details_key(id));
        }
        keys
    }
    pub(super) fn all_keys(&self) -> Vec<Key> {
        let mut keys = vec![REFRESH];
        keys.push(if self.expanded.is_some() { BACK } else { ADD });
        if self.controls.native_retry {
            keys.push(RETRY_CONTROL);
        }
        if let Some(page) = &self.page {
            for item in by_next_run(page) {
                keys.extend(self.item_keys(item, false));
            }
        }
        keys.extend(detail::keys(self, false));
        keys.extend(self.seen_keys());
        keys
    }
    pub(super) fn selected(&self, key: Key) -> bool {
        self.expanded.is_some_and(|id| details_key(id) == key)
            || self
                .controls
                .access
                .as_ref()
                .is_some_and(|form| detail::access_key(form.access) == key)
    }
    pub fn from_state(state: &Routines) -> Self {
        Self {
            revision: state.revision,
            page: state.held.clone(),
            loading: state.loading(),
            stale: state.stale,
            notice: state.notice,
            expanded: state.expanded,
            showing_access: state.showing_access && state.expanded.is_some(),
            detail: state.detail.data(),
            controls: state.controls_data(),
            activity: Activity::default(),
            home: None,
            timing: state.timing_seed().is_some() && !state.control_busy(),
            access_changeable: state.access_changeable(),
            creatable: false,
            seen: state
                .seen
                .lists
                .iter()
                .map(|list| (list.name.clone(), list.count))
                .collect(),
        }
    }
    /// Seen lists belong to the Bot and are available in each Routine's details.
    fn seen_keys(&self) -> impl Iterator<Item = Key> + '_ {
        self.seen
            .iter()
            .filter(|_| self.expanded.is_some() && !self.showing_access)
            .map(|(name, _)| seen_key(name))
    }
    /// With what the window knows of the Bot's conversations at work, and
    /// the name of the Bot's home workspace.
    pub fn knowing(mut self, activity: Activity, home: Option<String>) -> Self {
        self.activity = activity;
        self.home = home;
        self
    }
    pub fn with_creation(mut self, allowed: bool) -> Self {
        self.creatable = allowed;
        self
    }
    pub(super) fn overview(&self) -> bool {
        self.expanded.is_none()
    }
    pub(super) fn searchable(&self) -> bool {
        self.overview() && self.page.as_ref().is_some_and(|page| page.items.len() > 3)
    }
    fn matches_query(&self, item: &BotRoutineListItem, query: &str, lang: Lang) -> bool {
        self.expanded.is_some()
            || query.is_empty()
            || self.name_of(item, lang).to_lowercase().contains(query)
    }
    pub fn keys(&self) -> Vec<Key> {
        self.matching_keys("", Lang::En)
    }
    pub(super) fn matching_keys(&self, query: &str, lang: Lang) -> Vec<Key> {
        let mut keys = Vec::new();
        if self.expanded.is_some() {
            keys.push(BACK);
        } else if self.creatable {
            keys.push(ADD);
        }
        if self.controls.native_retry {
            keys.push(RETRY_CONTROL);
        }
        if let Some(page) = &self.page {
            for item in by_next_run(page) {
                if self.matches_query(item, query, lang) {
                    keys.extend(self.item_keys(item, true));
                }
            }
        }
        keys.extend(detail::keys(self, true));
        keys.extend(self.seen_keys());
        if !self.loading && self.refresh_offered() {
            keys.push(REFRESH);
        }
        keys
    }
    pub fn action(&self, key: Key) -> Option<Action> {
        if key == RETRY_CONTROL && self.controls.native_retry {
            return Some(Action::RetryControl);
        }
        if !self.keys().contains(&key) {
            return None;
        }
        if key == ADD {
            return Some(Action::Add);
        }
        if key == BACK {
            return if self.showing_access {
                Some(Action::AccessPage(self.expanded?, false))
            } else {
                Some(Action::All)
            };
        }
        if key == REFRESH {
            return Some(Action::Refresh);
        }
        if let Some((name, _)) = self.seen.iter().find(|(name, _)| seen_key(name) == key) {
            return Some(Action::Seen(name.clone()));
        }
        for item in &self.page.as_ref()?.items {
            let id = item.schedule_id;
            if key == details_key(id) {
                return Some(Action::Details(id));
            }
            if key == toggle_key(id) {
                return Some(Action::Toggle(id));
            }
            if key == test_key(id) {
                return Some(Action::Test(id));
            }
            if key == menu_key(id) {
                return Some(Action::Menu(id));
            }
            if key == decide_key(id) {
                let chat = self.deciding(item)?;
                return ChatId::parse(&chat.to_string()).map(Action::Decide);
            }
        }
        detail::action(self, key)
    }
    /// The names of the Routines in `ids`, as the list shows them.
    fn names(&self, ids: &[ScheduleId], lang: Lang) -> String {
        let page = self.page.as_ref();
        ids.iter()
            .map(|id| {
                page.and_then(|page| page.items.iter().find(|item| item.schedule_id == *id))
                    .and_then(live)
                    .map_or_else(
                        || t(lang, Words::BotsRoutine).to_owned(),
                        |live| live.name.to_owned(),
                    )
            })
            .collect::<Vec<_>>()
            .join(if lang == Lang::Ja || lang == Lang::ZhHans {
                "、"
            } else if lang == Lang::Ar {
                "، "
            } else {
                ", "
            })
    }
    /// *Refresh* is offered when the list may be old or said something.
    fn refresh_offered(&self) -> bool {
        self.stale || self.notice.is_some()
    }
    pub fn content(&self, surface: &Surface, engine: &mut TextEngine, lang: Lang) -> El {
        let mut content = col("Routine overview").gap(Space::S3).pad_y(Space::S4);
        content = content.child(if self.expanded.is_some() {
            row("Back to routines").child(
                link(
                    BACK,
                    t(
                        lang,
                        if self.showing_access {
                            Words::Back
                        } else {
                            Words::BotsRoutineAllBack
                        },
                    ),
                    false,
                )
                .ink(Ink::Secondary),
            )
        } else {
            let count = self.page.as_ref().map_or(0, |page| page.items.len());
            let label = if count == 1 {
                t(lang, Words::BotsRoutinesCountOne).to_owned()
            } else {
                fill(t(lang, Words::BotsRoutinesCount), &[&count.to_string()])
            };
            super::context_library::list_heading("Routine list heading", "Routines count", &label)
                .pad_start(Space::S2)
                .child(link(
                    ADD,
                    t(lang, Words::BotsRoutineAddShort),
                    !self.creatable,
                ))
        });
        if self.overview()
            && let Some(field) = surface.search_field(lang)
        {
            content = content.child(field);
        }
        if self.controls.native_retry {
            content = content.child(
                row("Unconfirmed Routine command")
                    .gap(Space::S2)
                    .child(line(t(lang, Words::BotsRoutineChecking)))
                    .child(surface.button(
                        engine,
                        RETRY_CONTROL,
                        t(lang, Words::BotsRetry).into(),
                        false,
                    )),
            );
        }
        if let Some(notice) = self.notice {
            content = content.child(line(t(lang, notice)));
        }
        if self.loading {
            content = content.child(line(t(lang, Words::BotsLoading)));
        }
        if self.stale && self.notice != Some(Words::BotsRoutinesStale) {
            content = content.child(line(t(lang, Words::BotsRoutinesStale)));
        }
        // What a Restore or an Unarchive said of the Routines.
        if let Some(restored) = &self.controls.restored {
            content = content.child(line(t(lang, Words::BotsRoutinesStayPaused)));
            if !restored.still_on.is_empty() {
                content = content.child(line(fill(
                    t(lang, Words::BotsRoutinesMayStillBeOn),
                    &[&self.names(&restored.still_on, lang)],
                )));
            }
        }
        if let Some(page) = &self.page {
            if page.items.iter().any(|item| self.deciding(item).is_some()) {
                content = content.child(line(t(lang, Words::BotsRoutinesNeedYou)));
            }
            if page.items.is_empty() {
                content = content.child(line(t(lang, Words::BotsRoutinesEmpty)));
                content = content.child(line(t(lang, Words::BotsRoutineCreateHint)));
            }
            let query = surface.query();
            let mut matched = false;
            for item in by_next_run(page) {
                if !self.matches_query(item, &query, lang) {
                    continue;
                }
                matched = true;
                if self.expanded == Some(item.schedule_id) {
                    content = content.child(self.page_of(item, surface, engine, lang));
                } else if self.expanded.is_none() {
                    content = content.child(self.group(item, surface, engine, lang));
                }
            }
            if !query.is_empty() && !matched && !page.items.is_empty() {
                content = content.child(line(fill(
                    t(lang, Words::UiLabNoResults),
                    &[&surface.search_value()],
                )));
            }
        }
        // **What the Routines have already reported** (2026-11-25): each
        // seen list, with how many items it holds; a name opens it.
        if self.expanded.is_some() && !self.showing_access && !self.seen.is_empty() {
            let heading = t(lang, Words::BotsSeenLists);
            content = content.child(
                row("Seen lists heading")
                    .pad_top(Space::S2)
                    .pad_start(Space::S2)
                    .child(
                        text(heading.to_uppercase())
                            .name_text(heading)
                            .named("Seen lists")
                            .role(roles::META)
                            .ink(Ink::Secondary)
                            .emphasis(true),
                    ),
            );
            for (name, count) in &self.seen {
                let items = fill(t(lang, Words::BotsSeenListItems), &[&count.to_string()]);
                content = content.child(
                    row("Seen list")
                        .items_center()
                        .gap(Space::S2)
                        .pad_start(Space::S2)
                        .child(
                            link(seen_key(name), name, false)
                                .name_text(format!("{name}, {items}"))
                                .truncate()
                                .fill(),
                        )
                        .child(
                            text(count.to_string())
                                .named("Seen list count")
                                .role(roles::META)
                                .ink(Ink::Secondary),
                        ),
                );
            }
        }
        if self.refresh_offered() {
            content = content.child(row("Refresh routines").child(surface.button(
                engine,
                REFRESH,
                t(lang, Words::BotsRoutinesRefresh).into(),
                self.loading,
            )));
        }
        content
    }

    /// The state of a row in words: what the owner confirmed, or the control
    /// that is on its way. Never a state nobody confirmed.
    fn state_words(&self, item: &BotRoutineListItem) -> Words {
        let id = item.schedule_id;
        match self.controls.doing(id) {
            Some(control::Doing::TurningOn) => return Words::BotsRoutineTurningOn,
            Some(control::Doing::Pausing) => return Words::BotsRoutinePausing,
            Some(control::Doing::Deleting) => return Words::BotsRoutineDeleting,
            _ => {}
        }
        if self.controls.checking == Some(id) {
            return Words::BotsRoutineChecking;
        }
        match &item.live {
            BotRoutineLiveObservation::Current { state, .. } => match state {
                ScheduleState::Active { .. } => Words::BotsRoutineOn,
                ScheduleState::Paused { .. } => Words::BotsRoutinePausedState,
                ScheduleState::HandoffPending { .. } => Words::ScheduleNavigatorHandoffPending,
                ScheduleState::Retired => Words::BotsRoutineRetired,
            },
            BotRoutineLiveObservation::NotLive {} => Words::BotsRoutineNotLive,
            _ => Words::BotsRoutineLiveUnavailable,
        }
    }

    /// The Routine's name, as the row and its page say it.
    fn name_of(&self, item: &BotRoutineListItem, lang: Lang) -> String {
        let id = item.schedule_id;
        let mut name = match &item.live {
            BotRoutineLiveObservation::Current { name, .. } => name.as_str().to_owned(),
            BotRoutineLiveObservation::NotLive {} => t(lang, Words::BotsRoutine).into(),
            _ => t(lang, Words::BotsRoutineSetup).into(),
        };
        // The selected detail names it, unless that detail is being read
        // again: the row then holds the newer word (a saved name).
        if self.expanded == Some(id)
            && !self.detail.loading
            && !self.detail.stale
            && let Some(current) = detail::heading(&self.detail, id, lang)
        {
            name = current;
        }
        name
    }

    /// The lines a Routine shows only when they matter: a state that is not
    /// simply on or off, a control on its way, a decision, a conflict.
    fn status_lines(
        &self,
        item: &BotRoutineListItem,
        surface: &Surface,
        engine: &mut TextEngine,
        lang: Lang,
        name: &str,
        mut group: El,
    ) -> El {
        let id = item.schedule_id;
        // A switch says on or off by itself (2026-11-24: "off is paused");
        // only a Routine without one, or one on its way, says its state.
        if switchable(item).is_none()
            || self.controls.doing(id).is_some()
            || self.controls.checking == Some(id)
        {
            group = group.child(line(t(lang, self.state_words(item))));
        }
        if switchable(item) == Some(false) && self.running(item) {
            group = group.child(line(t(lang, Words::BotsRoutineRunWillFinish)));
        }
        if self.deciding(item).is_some() {
            group = group
                .child(line(t(lang, Words::BotsRoutineNeedsYou)))
                .child(
                    row("Routine decision").child(
                        surface
                            .button(
                                engine,
                                decide_key(id),
                                t(lang, Words::BotsRoutineOpenDecision).into(),
                                self.loading || self.stale,
                            )
                            .name_text(format!(
                                "{}: {}",
                                t(lang, Words::BotsRoutineOpenDecision),
                                name
                            )),
                    ),
                );
        }
        if self
            .controls
            .restored
            .as_ref()
            .is_some_and(|restored| restored.needing_access.contains(&id))
        {
            group = group.child(line(t(lang, Words::BotsRoutineChooseAccessAgain)));
        }
        for note in self.controls.notes(id) {
            group = group.child(line(t(lang, *note)));
        }
        if item.creation.state != BotRoutineCreationState::Bound {
            group = group.child(line(t(
                lang,
                match item.creation.state {
                    BotRoutineCreationState::Prepared => Words::BotsMemoryPrepared,
                    BotRoutineCreationState::Unconfirmed => Words::BotsMemoryUnconfirmed,
                    BotRoutineCreationState::Conflict => Words::BotsRoutineConflict,
                    BotRoutineCreationState::Bound => unreachable!(),
                },
            )));
        }
        if let Some(refusal) = item.creation.refusal {
            group = group.child(line(t(
                lang,
                match refusal {
                    BotRoutineCreationRefusal::OriginMismatch => Words::BotsRoutineOriginChanged,
                    BotRoutineCreationRefusal::DocumentChanged => Words::BotsRoutineDocumentChanged,
                    BotRoutineCreationRefusal::OwnerChanged => Words::BotsRoutineOwnerChanged,
                    BotRoutineCreationRefusal::AuthorityChanged => {
                        Words::BotsRoutineAuthorityChanged
                    }
                },
            )));
        }
        group
    }

    /// **One row of the list**: the name and when it runs, which open the
    /// Routine's page, and its switch.
    fn group(
        &self,
        item: &BotRoutineListItem,
        surface: &Surface,
        engine: &mut TextEngine,
        lang: Lang,
    ) -> El {
        let id = item.schedule_id;
        let name = self.name_of(item, lang);
        // One line, cut with an ellipsis (2026-11-24: "Don't let the routine
        // title wrap"); its page says it whole.
        let mut words = col("Routine words").fill().gap(Space::S1).child(
            text(name.clone())
                .named("Routine name")
                .name_text(name.clone())
                .role(roles::ROW)
                .truncate(),
        );
        if let Some(timing) = timing_words(item, lang) {
            words = words.child(
                text(timing.clone())
                    .name_text(timing)
                    .named("Routine timing")
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .wrap(),
            );
        }
        // **The whole row is lit**, its switch too, with room round its
        // words (2026-11-24: "hover on the row should use the full
        // background color", "add more padding"). The row opens the
        // Routine; the switch inside it is its own target.
        let mut head = row("Routine heading")
            .gap(Space::S2)
            .pad_x(Space::S2)
            .pad_y(Space::S2_5)
            .radius(koru_draw::theme::Radius::M)
            .items_center()
            .id(details_key(id))
            .hit()
            .focusable()
            .states(&LINK_STATES)
            .activity([toggle_key(id)])
            .semantics(Role::Button)
            .name_text(name.clone())
            .child(words);
        // **When it runs next, at a glance** (2026-11-24: "We should add
        // next run"): "in 2h" by the switch, the exact time for assistive
        // technology. Only where the owner gave one exact time.
        if let Some(at) = next_at(item) {
            let now = now_ms();
            let soon = if at - now < 60_000 {
                koru_i18n::t(lang, Words::TimeNow).to_owned()
            } else {
                fill(
                    t(lang, Words::BotsRoutineNextIn),
                    &[&koru_i18n::time::relative_narrow(lang, now, at)],
                )
            };
            head = head.child(
                row("Routine next run")
                    .gap(Space::S1)
                    .items_center()
                    .name_text(fill(t(lang, Words::BotsRoutineNextAt), &[&date(lang, at)]))
                    .child(
                        koru_draw::el::icon(koru_draw::icons::CLOCK, koru_draw::theme::IconSize::S)
                            .decorative()
                            .ink(Ink::Secondary),
                    )
                    .child(
                        text(soon)
                            .named("Routine next")
                            .role(roles::META)
                            .ink(Ink::Secondary),
                    ),
            );
        }
        if let Some(on) = switchable(item) {
            let pending = self.controls.doing(id).is_some() || self.controls.checking == Some(id);
            let disabled = !self.controllable();
            let focused = surface.focus == Some(toggle_key(id));
            head = head.child(
                leaf(
                    "Routine switch",
                    ToggleLeaf {
                        on,
                        enabled: !disabled,
                        pending,
                        focused,
                        rtl: lang.is_rtl(),
                    },
                )
                .semantic()
                .id(toggle_key(id))
                .hit()
                .focusable()
                .disabled(disabled)
                .semantics(Role::Button)
                .selected(on)
                .name_text(fill(
                    t(
                        lang,
                        if on {
                            Words::BotsRoutinePauseName
                        } else {
                            Words::BotsRoutineTurnOnName
                        },
                    ),
                    &[&name],
                )),
            );
        }
        let group = col("Routine")
            .id(Key::model(id.as_uuid().as_u128(), "routine-group"))
            .semantics(Role::Group)
            .name_text(name.clone())
            .gap(Space::S1)
            .child(head);
        self.status_lines(item, surface, engine, lang, &name, group)
    }

    /// The selected routine's schedule, actions and run history.
    fn page_of(
        &self,
        item: &BotRoutineListItem,
        surface: &Surface,
        engine: &mut TextEngine,
        lang: Lang,
    ) -> El {
        let id = item.schedule_id;
        let name = self.name_of(item, lang);
        let title = text(name.clone())
            .named("Routine name")
            .semantics(Role::Heading)
            .name_text(name.clone())
            .role(roles::POPOVER_HEADING)
            .emphasis(true)
            .fill()
            .wrap();
        let mut heading = row("Routine detail heading")
            .items_center()
            .gap(Space::S2)
            .child(title);
        if !self.showing_access {
            heading = heading.child(
                row("Routine options")
                    .id(menu_key(id))
                    .radius(koru_draw::theme::Radius::M)
                    .items_center()
                    .pad(Space::S1)
                    .states(&LINK_STATES)
                    .hit()
                    .focusable()
                    .semantics(Role::Button)
                    .name_text(t(lang, Words::A11yMoreActions))
                    .child(
                        koru_draw::el::icon(
                            koru_draw::icons::DOTS_THREE,
                            koru_draw::theme::IconSize::M,
                        )
                        .decorative(),
                    ),
            );
        }
        let mut page = col("Routine")
            .id(Key::model(id.as_uuid().as_u128(), "routine-group"))
            .semantics(Role::Group)
            .name_text(name.clone())
            .gap(Space::S2)
            .child(heading);
        if self.showing_access {
            return page.child(detail::content(self, surface, engine, lang));
        }
        let schedule = self
            .detail
            .held
            .as_ref()
            .filter(|d| d.schedule_id == id && !self.detail.stale && !self.detail.loading)
            .and_then(|d| match &d.live {
                RoutineDetailLive::Current { recurrence, .. } => Some(rule_words(recurrence, lang)),
                _ => None,
            })
            .or_else(|| timing_words(item, lang));
        let timing = [schedule, detail::next(self, item, lang)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        if !timing.is_empty() {
            page = page.child(line(timing).named("Routine timing"));
        }
        page = self.status_lines(item, surface, engine, lang, &name, page);
        let (edit_width, edit) = detail::button(
            surface,
            engine,
            detail::EDIT_TIMING,
            t(lang, Words::RoutineEditorHeading),
            koru_draw::icons::PENCIL,
            !self.timing,
        );
        let actions = if switchable(item).is_some() {
            let label = t(
                lang,
                if self.controls.doing(id) == Some(control::Doing::Testing) {
                    Words::BotsRoutineTestStarting
                } else {
                    Words::BotsRoutineRunNow
                },
            );
            let (run_width, run) = detail::button(
                surface,
                engine,
                test_key(id),
                label,
                koru_draw::icons::PLAY,
                !self.test_enabled(item),
            );
            let run = run.name_text(format!("{label}: {name}"));
            let profile = koru_draw::theme::Profile::Desktop;
            let width = surface.area.w - 2. * surface.horizontal_inset().px(profile);
            if run_width + edit_width + Space::S2.px(profile) > width {
                col("Routine actions")
                    .gap(Space::S1)
                    .child(row("Run action").child(run))
                    .child(row("Edit action").child(edit))
            } else {
                row("Routine actions").gap(Space::S2).child(run).child(edit)
            }
        } else {
            row("Routine actions").child(edit)
        };
        page.child(actions.pad_y(Space::S1))
            .child(detail::content(self, surface, engine, lang))
    }
}

/// **When a Routine runs, in words** ("Every day at 8:00 AM"), from the
/// timing its row carries.
fn timing_words(item: &BotRoutineListItem, lang: Lang) -> Option<String> {
    let BotRoutineLiveObservation::Current {
        recurrence: Some(rule),
        ..
    } = &item.live
    else {
        return None;
    };
    Some(rule_words(rule, lang))
}

fn rule_words(rule: &koru_recurrence::RecurrenceRule, lang: Lang) -> String {
    crate::schedule_words::format_parts(
        rule.cron().parts(),
        &koru_i18n::time::LocaleFormat::for_system(Some(lang.tag()), None),
    )
}

/// A row or link that acts: lit under the pointer, ringed under the keyboard.
pub(super) static LINK_STATES: koru_draw::el::StateRecipe = koru_draw::el::StateRecipe {
    name: "routine link",
    base: koru_draw::el::Look::NONE,
    selected: koru_draw::el::Look::NONE,
    hover: koru_draw::el::Look::bg(koru_draw::theme::Surface::Hover),
    pressed: koru_draw::el::Look::NONE,
    selected_hover: koru_draw::el::Look::NONE,
    selected_pressed: koru_draw::el::Look::NONE,
    disabled: koru_draw::el::Look::NONE,
    focus: Some(koru_draw::el::Ring::Line(koru_draw::theme::Line::Focus)),
};

/// A text link in the accent: *+ Add*, *All routines*.
fn link(key: Key, label: &str, disabled: bool) -> El {
    text(label)
        .named("Routine link")
        .id(key)
        .role(roles::ROW)
        .ink(if disabled { Ink::Hint } else { Ink::Accent })
        .pad_x(Space::S1)
        .pad_y(Space::S0_5)
        .radius(koru_draw::theme::Radius::S)
        .hit()
        .focusable()
        .disabled(disabled)
        .states(&LINK_STATES)
        .semantics(Role::Button)
        .name_text(label)
}

/// The access a Routine has now, in one line.
pub(super) fn access_now(lang: Lang, grant: &BotRoutineGrantSummary) -> String {
    match grant.access {
        BotAccess::Default => fill(
            t(lang, Words::BotsRoutineAccessNowDefault),
            &[&grant.selected_page_count.to_string()],
        ),
        BotAccess::Workspace => t(lang, Words::BotsRoutineAccessNowWorkspace).into(),
    }
}
fn line(value: impl Into<String>) -> El {
    let value = value.into();
    text(value.clone())
        .name_text(value)
        .named("Routine observation")
        .role(roles::META)
        .ink(Ink::Secondary)
        .wrap()
}
pub(crate) fn date(lang: Lang, ms: i64) -> String {
    let value = crate::format::absolute_local(lang, ms);
    if value.is_empty() {
        t(lang, Words::BotsRoutineDateUnavailable).into()
    } else {
        value
    }
}
/// **The Routines in the order they run next** (Steven, 2026-11-25:
/// "Sort routines by what's running next"): those with a confirmed next run
/// first, soonest at the top; a paused one, or one whose next run is not
/// known, after them in the order the service listed it. Drawn and walked by
/// the keyboard in this one order.
pub(super) fn upcoming(state: &Routines, lang: Lang) -> Vec<(String, String)> {
    let Some(page) = &state.held else {
        return vec![];
    };
    let data = Data::from_state(state);
    by_next_run(page)
        .into_iter()
        .filter_map(|item| {
            Some((
                data.name_of(item, lang),
                crate::format::absolute_local(lang, next_at(item)?),
            ))
        })
        .take(3)
        .collect()
}

fn by_next_run(page: &BotRoutineListPage) -> Vec<&BotRoutineListItem> {
    let mut items: Vec<_> = page.items.iter().collect();
    items.sort_by_key(|item| next_at(item).map_or((true, i64::MAX), |at| (false, at)));
    items
}
/// The exact next run the owner confirmed for a Routine that is on.
fn next_at(item: &BotRoutineListItem) -> Option<i64> {
    match &item.live {
        BotRoutineLiveObservation::Current {
            state: ScheduleState::Active { .. },
            next: RoutineNextObservation::Exact { at_ms },
            ..
        } => Some(*at_ms),
        _ => None,
    }
}
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}
impl BotView {
    pub(super) fn routines_pass(&mut self) -> bool {
        // The native history's next due instant requests one fresh read.
        let ticked = self.routines.control_tick(now_ms());
        let Some(command) = self
            .routines
            .read()
            .or_else(|| self.routines.detail.read())
            .or_else(|| self.routines.startup_read())
            .or_else(|| self.routines.seen_read())
        else {
            return ticked;
        };
        let seen = matches!(&command, crate::bots::link::Command::Seen { .. });
        let detail = matches!(
            &command,
            crate::bots::link::Command::ReadRoutineDetail { .. }
        );
        let startup = matches!(&command, crate::bots::link::Command::RoutineStartup { .. });
        let sent = self.link.as_ref().is_some_and(|link| link.send(command));
        if !sent {
            if seen {
                self.routines.seen.unsent();
            } else if startup {
                self.routines.startup_unsent();
            } else if detail {
                self.routines.detail_unsent();
            } else {
                self.routines.unsent();
            }
        }
        let mut work = self.work.get();
        work.commands += usize::from(sent);
        self.work.set(work);
        true
    }
    /// When native controls or occurrence history next need a refresh.
    /// `None` while the Routines are hidden.
    pub(super) fn routines_deadline(&self, now: std::time::Instant) -> Option<std::time::Instant> {
        let at = self.routines.control_deadline()?;
        let wait = u64::try_from(at.saturating_sub(now_ms())).unwrap_or(0);
        Some(
            now.checked_add(std::time::Duration::from_millis(wait))
                .unwrap_or(now),
        )
    }
    /// Send one owner control, or say that nothing was sent.
    pub(crate) fn send_routine_control(
        &mut self,
        command: Option<crate::bots::link::Command>,
    ) -> bool {
        let Some(command) = command else {
            return false;
        };
        if !self.link.as_ref().is_some_and(|link| link.send(command)) {
            self.routines.control_unsent();
        }
        true
    }
    pub(crate) fn perform_context_routine(&mut self, action: Action) -> bool {
        match action {
            Action::Seen(list) => {
                self.routine_request = Some(Box::new((RoutineAsk::Seen, None, list)));
                true
            }
            Action::Add => {
                if !self.can_create_routine() {
                    return false;
                }
                self.routine_create_request = true;
                true
            }
            Action::All => self
                .routines
                .expanded
                .is_some_and(|id| self.routines.toggle(id)),
            Action::RetryControl => {
                if let Some(command) = self.routines.startup_retry() {
                    if !self.link.as_ref().is_some_and(|link| link.send(command)) {
                        self.routines.startup_unsent();
                    }
                    return true;
                }
                let command = self.routines.retry_native();
                self.send_routine_control(command)
            }
            Action::Refresh => self.routines.refresh(),
            Action::Details(schedule) => self.routines.toggle(schedule),
            Action::RefreshDetail => self.routines.detail_refresh(false),
            Action::OlderHistory => self.routines.history_older(),
            Action::Toggle(schedule) => {
                let command = self.routines.toggle_routine(schedule);
                self.send_routine_control(command)
            }
            Action::Test(schedule) => {
                let command = self.routines.test_routine(schedule);
                self.send_routine_control(command)
            }
            Action::AccessPage(schedule, open) => self.routines.set_access_page(schedule, open),
            Action::Menu(_) | Action::Metrics(_) => false, // Handled by the window.
            Action::Delete(schedule) => {
                let Some(name) = self
                    .routines
                    .name(schedule)
                    .filter(|_| self.routines.deletable(schedule))
                else {
                    return false;
                };
                self.routine_request = Some(Box::new((RoutineAsk::Delete, Some(schedule), name)));
                true
            }
            Action::ChangeAccess => self.routines.open_access(),
            Action::ChooseAccess(access) => self.routines.choose_access(access),
            Action::CancelAccess => self.routines.cancel_access(),
            Action::SaveAccess => {
                let command = self.routines.save_access();
                self.send_routine_control(command)
            }
            Action::EditTiming => {
                let Some(seed) = self.routines.timing_seed() else {
                    return false;
                };
                self.routine_timing_request = Some(Box::new(seed));
                true
            }
            Action::Review(occurrence) => {
                self.show_routine_result(occurrence);
                true
            }
            Action::Open(chat) | Action::Decide(chat) => {
                let command = if matches!(action, Action::Decide(_)) {
                    self.routines.open_decision(chat)
                } else {
                    self.routines.open(chat)
                };
                let Some(command) = command else {
                    return false;
                };
                if !self.link.as_ref().is_some_and(|link| link.send(command)) {
                    self.routines.invalidate();
                }
                true
            }
        }
    }
    pub(crate) fn take_routine_open(&mut self) -> Option<(koru_ai_core::bots::BotId, ChatId)> {
        self.routines.take_open()
    }
    pub(crate) fn take_routine_startup_offer(&mut self) -> bool {
        std::mem::take(&mut self.routines.startup_offer)
    }
    fn take_routine_request(&mut self, ask: RoutineAsk) -> Option<(Option<ScheduleId>, String)> {
        if self
            .routine_request
            .as_ref()
            .is_some_and(|request| request.0 == ask)
        {
            self.routine_request
                .take()
                .map(|request| (request.1, request.2))
        } else {
            None
        }
    }
    /// The Routine whose *Delete* was pressed, and its name, taken once:
    /// the window asks first.
    pub(crate) fn take_routine_delete_request(&mut self) -> Option<(ScheduleId, String)> {
        let (schedule, name) = self.take_routine_request(RoutineAsk::Delete)?;
        Some((schedule?, name))
    }
    /// The seen list asked for, taken once: the window opens it as a note.
    pub(crate) fn take_seen_list_request(&mut self) -> Option<String> {
        self.take_routine_request(RoutineAsk::Seen)
            .map(|(_, list)| list)
    }
    /// **Delete, answered yes**: the command goes, or nothing could be sent.
    pub(crate) fn delete_routine(&mut self, schedule: ScheduleId) -> bool {
        let command = self.routines.delete_routine(schedule);
        self.send_routine_control(command)
    }
    /// The Routine whose timing dialog was asked for, taken once: the window
    /// opens it.
    pub(crate) fn take_routine_timing_request(&mut self) -> Option<control::TimingSeed> {
        self.routine_timing_request.take().map(|seed| *seed)
    }
    /// **Save in the timing dialog**: one command, or the sentence for why
    /// nothing was sent.
    pub(crate) fn save_routine_timing(
        &mut self,
        schedule: ScheduleId,
        name: koru_delegate_schedule::ScheduleName,
        recurrence: koru_recurrence::RecurrenceRule,
        objective: Option<String>,
        run: Option<koru_ai_core::bots::routines::RoutineRun>,
    ) -> Result<(), Words> {
        let command = self
            .routines
            .save_timing(schedule, name, recurrence, objective, run)?;
        if !self.link.as_ref().is_some_and(|link| link.send(command)) {
            self.routines.control_unsent();
        }
        Ok(())
    }
}

impl BotView {
    /// **A Routine run's row says what it took and spent** (2026-11-26):
    /// the tooltip of the row under `key`, from the run's report; `None`
    /// for any other element, or a run nothing was measured for.
    pub(crate) fn run_tooltip(&self, key: koru_draw::el::Key) -> Option<String> {
        let data = self.routines.detail.data();
        let snapshot = data.snapshot.as_ref()?;
        let item = snapshot
            .occurrences
            .iter()
            .find(|item| detail::occurrence_key(item.id) == key)?;
        detail::run_tooltip(crate::format::lang(), item.run.as_ref()?)
    }
}
