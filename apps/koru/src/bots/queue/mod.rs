// SPDX-License-Identifier: MPL-2.0

//! The transient Inbox tab. Only the hub watches for changes. A read
//! carries the scope, boot, revision and navigation epoch. A write instead
//! belongs to an exact card opening and may outlive it.
mod actions;
mod directory;
pub(crate) use directory::ChatSearchReader;
mod elements;
mod history;
pub(crate) mod small;
#[cfg(test)]
mod tests;
mod view;
mod worker;

use crate::bots_hub::{Interest, Listener, Problem, Scope, Snapshot};
use koru_ai_core::{
    ChatId,
    bots::{BotId, queue::*, threads},
};
use koru_ai_wire::{bot_routines as routine, bot_threads as thread};
use koru_draw::{
    el::{Frame, Key as Id, TextCache},
    text::TextEngine,
};
use koru_i18n::{Key, Lang, t};
use koru_ui::text_input::TextInput;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;
use worker::{Fault, Job, Pending, Read, Reply, Worker, Write};

fn total(c: Count) -> u64 {
    c.to_answer + c.to_read
}
fn number(l: Lang, n: u64) -> String {
    koru_i18n::time::LocaleFormat::for_system(Some(l.tag()), None)
        .whole_number_input(n.min(u32::MAX as u64) as u32)
}

#[derive(Clone)]
struct Opened {
    card: Card<routine::ReviewItem>,
    text: String,
    run: Option<Arc<koru_ai_core::bots::routines::RoutineRunReport>>,
    settled: bool,
}

impl Opened {
    fn id(&self) -> CardId {
        self.card.address.order.id
    }
}

#[derive(Clone, Default)]
struct Draft {
    values: HashMap<usize, String>,
    options: HashMap<usize, usize>,
}

impl Draft {
    fn has_text(&self) -> bool {
        self.values.values().any(|v| !v.is_empty())
    }
    fn text(&self) -> String {
        let mut fields: Vec<_> = self.values.iter().collect();
        fields.sort_unstable_by_key(|p| *p.0);
        fields
            .iter()
            .map(|p| p.1.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Default)]
struct Session {
    drafts: HashMap<CardId, (Opened, Draft)>,
    retries: HashMap<Option<CardId>, Pending>,
    answered: u64,
    read: u64,
}

/// Kept by the window, including while this transient tab is closed.
#[derive(Default, Clone)]
pub(crate) struct Sessions(Rc<RefCell<HashMap<Scope, Rc<RefCell<Session>>>>>);
impl Sessions {
    fn get(&self, scope: Scope) -> Rc<RefCell<Session>> {
        self.0.borrow_mut().entry(scope).or_default().clone()
    }
}

#[derive(Clone)]
struct Chip {
    filter: Filter,
    label: String,
    count: u64,
    avatar: Option<u8>,
}

fn chips(rows: &Rows, root: Option<Uuid>, snapshot: &Snapshot) -> Vec<Chip> {
    let mut chips = vec![];
    if let Some(bot) = root {
        let mut other = total(rows.total);
        for info in &rows.routines {
            let count = info.share.results + info.share.questions;
            other = other.saturating_sub(count);
            chips.push(Chip {
                filter: Filter::Routine(info.share.routine),
                label: info.share.name.clone(),
                count,
                avatar: None,
            });
        }
        if other != 0 {
            chips.push(Chip {
                filter: Filter::Chats(bot),
                label: String::new(),
                count: other,
                avatar: None,
            });
        }
    } else {
        for item in &rows.listed {
            let count = total(item.count);
            if let Some(id) = item.room {
                let name = snapshot
                    .rooms
                    .iter()
                    .find(|r| r.thread == id)
                    .map(|r| r.title.clone())
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| {
                        snapshot
                            .activity
                            .rooms
                            .iter()
                            .find(|r| r.thread.as_uuid() == id)
                            .map(|r| r.title.clone())
                    })
                    .filter(|name| !name.trim().is_empty())
                    .or_else(|| {
                        rows.rows
                            .iter()
                            .find(|r| r.first.room && r.first.thread == id)
                            .map(|r| r.title.clone())
                    })
                    .unwrap_or_default();
                chips.push(Chip {
                    filter: Filter::Room(id),
                    label: name,
                    count,
                    avatar: None,
                });
            } else if let Some(id) = item.bot
                && let Some(bot) = snapshot.bots.iter().find(|b| b.id.as_uuid() == id)
            {
                chips.push(Chip {
                    filter: Filter::ListedBot(id),
                    label: bot.config.name.clone(),
                    count,
                    avatar: Some(bot.avatar()),
                });
            }
        }
    }
    chips
}

#[derive(Clone, Copy)]
struct Seek {
    start: Option<CardId>,
}

/// Only navigation survives a floating window close. The next window
/// reads the card again, without restoring a draft, menu or pending action.
pub(crate) struct Bookmark {
    root: Option<Uuid>,
    filter: Option<Filter>,
    seek: Option<Seek>,
    seen: HashSet<CardId>,
    previous_cards: Vec<CardId>,
    entrance: Option<(Action, Option<Filter>, usize, f32)>,
}

impl Bookmark {
    pub(crate) fn open(&self) -> Open {
        Open {
            bot: self.root,
            filter: self.filter,
            ..Default::default()
        }
    }
}

// A navigation destination only. Never replay a decision, clear, or other
// action from an old card. A requested card is read again against the Inbox.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum InboxPlace {
    History,
    Calendar,
    Entry(CardId),
    Card(Option<Filter>, Option<CardId>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Boundary {
    Sequence(u64),
    Cards(blake3::Hash),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clear {
    pub bot: Uuid,
    pub routine: Option<Uuid>,
    pub boundary: Boundary,
    pub count: u64,
    pub pause: Option<u32>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Open {
    pub bot: Option<Uuid>,
    pub filter: Option<Filter>,
    pub clear: Option<Clear>,
    pub direct: bool,
    pub menu: bool,
}

impl Open {
    pub(crate) fn pill(id: Uuid, request: koru_ai_ui::QueueRequest) -> Self {
        use koru_ai_ui::QueueRequest;
        let mut open = Self {
            bot: Some(id),
            ..Default::default()
        };
        match request {
            QueueRequest::Open { routine, direct } => {
                open.filter = routine.map(Filter::Routine);
                open.direct = direct;
            }
            QueueRequest::Menu => open.menu = true,
            QueueRequest::Clear { count, through } => {
                open.clear = Some(Clear {
                    bot: id,
                    routine: None,
                    boundary: Boundary::Sequence(through),
                    count,
                    pause: None,
                })
            }
        }
        open
    }
}

pub(crate) enum Target {
    Return,
    Edit(BotId, Uuid),
    Metrics(Uuid),
    Thread(super::roster::RosterBot, ChatId),
    Quote(super::roster::RosterBot, String),
    Room(ChatId),
    Document(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Conversation(Uuid),
    MoreThreads,
    ViewHistory,
    Return,
    History(history::Move),
    RunDetails,
    SetEnabled {
        routine: Uuid,
        revision: u32,
        enabled: bool,
    },
    Filter(Option<Filter>),
    Overflow,
    Start,
    View(CardId),
    Draft(CardId),
    Back,
    PreviousCard,
    NextCard,
    Next,
    ClearSearch,
    Input(usize),
    Option(usize, usize),
    Decide(usize),
    Reply,
    AddContext,
    InsertPath(koru_ai_ui::ComputerPickerKind),
    Dictate,
    CopyResult,
    Save,
    Done,
    Run,
    RetryStart,
    Stop,
    Continue,
    OpenThread,
    OpenDocument(Uuid),
    UseDraft,
    Edit(Uuid),
    Metrics(Uuid),
    Menu(Uuid),
    More(CardId),
    Clear(Clear),
    RememberClear,
    Confirm,
    Cancel,
    Retry(Uuid),
    Copy,
    Discard,
    Reload,
    MoreRows,
    Earlier,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Calendar,
    Context,
    RunDetails,
    Chips,
    Bot(Uuid),
    Row(CardId),
    Confirm(Clear),
}

pub(crate) struct QueueView {
    directory: Option<directory::Directory>,
    history: Option<history::History>,
    owner: Uuid,
    zone: koru_time_zone::SystemZone,
    frozen: Option<(u64, Vec<RoutineCount>, Option<Clear>)>,
    menu_pointer: Option<(f32, f32)>,
    pub(crate) floating: bool,
    path_request: Option<koru_ai_ui::ComputerPickerKind>,
    path_opening: Option<u64>,
    wants_voice: bool,
    recording: Option<(u64, CardId)>,
    transition: Option<(String, u64)>,
    transition_toast: Option<(koru_ui::Toast, Instant)>,
    scope: Scope,
    sessions: Sessions,
    session: Rc<RefCell<Session>>,
    listener: Option<Listener>,
    worker: Option<Worker>,
    snapshot: Option<Arc<Snapshot>>,
    root: Option<Uuid>,
    filter: Option<Filter>,
    epoch: u64,
    opening: u64,
    visible: bool,
    dirty: bool,
    reading: bool,
    pending: Option<Pending>,
    copying: Option<CardId>,
    rows: Option<Rows>,
    first: usize,
    size: usize,
    more: bool,
    chips: Vec<Chip>,
    catalog: Vec<RoutineCount>,
    current: Option<Opened>,
    seen: HashSet<CardId>,
    previous_cards: Vec<CardId>,
    seek: Option<Seek>,
    // A page question must never advance into an unrelated thread.
    attached: Option<(Uuid, CardId)>,
    ended: bool,
    menu: Option<Menu>,
    remember_clear: bool,
    direct_clear: Option<Clear>,
    notice: Option<Key>,
    problem: Option<Problem>,
    target: Option<Target>,
    deadline: Option<Instant>,
    // All geometry, hit testing and accessibility come from one frame.
    engine: TextEngine,
    cache: TextCache,
    review_body: RefCell<koru_ai_ui::ReviewBody>,
    viewport: (f32, f32),
    scroll: f32,
    drag: Option<f32>,
    frame: Option<Frame>,
    // Keep at most one painted list or card. While advancing, its controls are
    // retired immediately but its pixels remain until the next read lands.
    review_tree: Option<Box<koru_draw::el::El>>,
    advancing_frame: Option<Frame>,
    // The card behind the filter menu. The menu owns hit testing.
    menu_underlay: Option<Frame>,
    controls: Vec<(Id, Action)>,
    focus: Option<Action>,
    hot: Option<Action>,
    inputs: Vec<Rc<RefCell<TextInput>>>,
    // Keep the actual field (including selection) while a card owns inputs.
    search: Rc<RefCell<TextInput>>,
    revision: u64,
    return_to: Option<Action>,
    menu_scroll: f32,
    entrance: Option<(Action, Option<Filter>, usize, f32)>,
    anchor: Option<(CardId, f32)>,
}

impl QueueView {
    pub(crate) fn bot_row(&self, bot: BotId) -> Option<crate::bots::roster::RosterBot> {
        self.snapshot
            .as_ref()?
            .bots
            .iter()
            .find(|row| row.id == bot)
            .cloned()
            .map(Into::into)
    }

    pub(crate) fn new(scope: Scope, sessions: Sessions, open: Open) -> Self {
        let zone = if cfg!(test) {
            koru_time_zone::SystemZone::utc()
        } else {
            koru_time_zone::SystemZone::detect()
        };
        Self::with_zone(scope, sessions, open, zone)
    }
    fn with_zone(
        scope: Scope,
        sessions: Sessions,
        open: Open,
        zone: koru_time_zone::SystemZone,
    ) -> Self {
        let session = sessions.get(scope);
        let mut engine = TextEngine::new();
        let search = Rc::new(RefCell::new(TextInput::with_text(
            &mut engine,
            koru_draw::theme::role::ui(),
            "",
        )));
        let direct_clear = open.clear.filter(|clear| {
            clear.pause.is_none() && koru_ai_ui::skips_result_clear_confirmation(scope.profile)
        });
        let prompt_clear = open.clear.filter(|_| direct_clear.is_none());
        Self {
            directory: None,
            history: None,
            owner: Uuid::new_v4(),
            zone,
            frozen: None,
            menu_pointer: None,
            floating: false,
            path_request: None,
            path_opening: None,
            wants_voice: false,
            recording: None,
            transition: None,
            transition_toast: None,
            scope,
            session,
            sessions,
            listener: None,
            worker: None,
            snapshot: None,
            root: open.bot,
            filter: open.filter,
            epoch: 1,
            opening: 1,
            visible: false,
            dirty: true,
            reading: false,
            pending: None,
            copying: None,
            rows: None,
            first: 0,
            size: 200,
            more: false,
            chips: vec![],
            catalog: vec![],
            current: None,
            seen: HashSet::new(),
            previous_cards: vec![],
            seek: open.direct.then_some(Seek { start: None }),
            attached: None,
            ended: false,
            remember_clear: false,
            direct_clear,
            menu: prompt_clear
                .map(Menu::Confirm)
                .or_else(|| open.bot.filter(|_| open.menu).map(Menu::Bot)),
            notice: None,
            problem: None,
            target: None,
            deadline: None,
            engine,
            cache: TextCache::default(),
            review_body: RefCell::default(),
            viewport: (0., 0.),
            scroll: 0.,
            drag: None,
            frame: None,
            review_tree: None,
            advancing_frame: None,
            menu_underlay: None,
            controls: vec![],
            focus: prompt_clear.map(|_| Action::Cancel),
            hot: None,
            inputs: vec![search.clone()],
            search,
            revision: 1,
            return_to: None,
            menu_scroll: 0.,
            entrance: None,
            anchor: None,
        }
    }

    pub(crate) fn open(&mut self, scope: Scope, open: Open) {
        let floating = self.floating;
        let viewport = self.viewport;
        let epoch = self.epoch + 1;
        let opening = self.opening + 1;
        let revision = self.revision + 1;
        // Keep processing a pending receipt, even if the person reopens from
        // another Bot while waiting for the answer.
        let worker = self.worker.take();
        let pending = self.pending.take();
        let reading = self.reading;
        *self = Self::new(scope, self.sessions.clone(), open);
        self.floating = floating;
        self.viewport = viewport;
        self.worker = worker;
        self.pending = pending;
        self.reading = reading;
        self.epoch = epoch;
        self.opening = opening;
        self.revision = revision;
    }

    pub(crate) fn bookmark(&self) -> Bookmark {
        let seek = self
            .seek
            .or_else(|| self.id().map(|id| Seek { start: Some(id) }));
        let mut seen = self.seen.clone();
        // select() marks even the card currently on screen as seen.
        if let Some(id) = seek.and_then(|s| s.start) {
            seen.remove(&id);
        }
        Bookmark {
            root: self.root,
            filter: self.filter,
            seek,
            seen,
            previous_cards: self.previous_cards.clone(),
            entrance: self.entrance,
        }
    }

    pub(crate) fn restore_bookmark(&mut self, bookmark: Bookmark) {
        self.seek = bookmark.seek;
        self.seen = bookmark.seen;
        self.previous_cards = bookmark.previous_cards;
        self.entrance = bookmark.entrance;
    }

    fn attach(&mut self, thread: Uuid, id: CardId) {
        self.open(self.scope, Open::default());
        self.attached = Some((thread, id));
        self.seek = Some(Seek { start: Some(id) });
    }

    pub(crate) fn visibility(&mut self, scope: Option<Scope>, visible: bool) -> bool {
        let changed =
            scope.is_some_and(|s| s != self.scope) || self.visible != (scope.is_some() && visible);
        if scope.is_none() && !self.visible && self.snapshot.is_none() {
            self.direct_clear = None;
            return false;
        }
        if let Some(next) = scope
            && next != self.scope
        {
            self.open(next, Open::default());
        }
        let was_visible = self.visible;
        self.visible = visible && scope.is_some();
        if !self.visible {
            if was_visible || scope.is_none() {
                self.direct_clear = None;
            }
            self.end_composition();
            self.path_opening = None;
            self.path_request = None;
            self.listener = None;
            self.deadline = None;
            if scope.is_none() {
                self.directory = None;
                self.reset_search();
                self.history = None;
                self.snapshot = None;
                self.current = None;
                self.rows = None;
                self.reset_controls();
            }
        } else if self.listener.is_none() {
            let interest = if self.root.is_none() && self.attached.is_none() {
                Interest::Directory
            } else {
                Interest::List
            };
            self.listener = Listener::listen(self.scope, interest);
            self.deadline = Some(Instant::now());
        }
        changed
    }

    fn opening_from_list(&self) -> bool {
        self.entrance.is_some()
            && self.seek.is_some()
            && self.current.is_none()
            && self.rows.is_some()
            && self.transition.is_none()
    }

    fn reset_controls(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        let advancing =
            (self.current.is_some() || self.transition.is_some() || self.opening_from_list())
                && self.problem.is_none()
                && self.notice.is_none()
                && self.menu.is_none()
                && (self.seek.is_some()
                    || self
                        .pending
                        .as_ref()
                        .is_some_and(|p| p.card.is_some() && p.opening == self.opening));
        if advancing && self.review_tree.is_some() {
            if self.frame.is_some() {
                self.advancing_frame = self.frame.take();
            }
        } else {
            self.frame = None;
            self.review_tree = None;
            self.advancing_frame = None;
        }
        self.menu_underlay = None;
        self.controls.clear();
        self.hot = None;
    }

    fn invalidate_read(&mut self) {
        self.epoch += 1;
        self.dirty = true;
        self.reset_controls();
    }

    fn supports_importance(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|s| s.features.importance)
    }

    fn shared_review(&self) -> bool {
        !self.floating
            && self.attached.is_none()
            && self
                .current
                .as_ref()
                .is_some_and(|c| !c.settled && matches!(c.id(), CardId::Result(_)))
    }

    fn returns_to_chat(&self) -> bool {
        self.root.is_some() && self.entrance.is_none() && self.current.is_some()
    }

    fn supports_history(&self) -> bool {
        self.attached.is_none() && self.snapshot.as_ref().is_some_and(|s| s.features.history)
    }

    fn stamp(&self) -> Option<Stamp> {
        Some(self.snapshot.as_ref()?.waiting.as_ref()?.stamp)
    }
    fn id(&self) -> Option<CardId> {
        self.current.as_ref().map(Opened::id)
    }

    fn request(&self) -> Option<Read> {
        let snapshot = self.snapshot.clone()?;
        snapshot.waiting.as_ref()?;
        let mut check: Vec<_> = self
            .session
            .borrow()
            .drafts
            .iter()
            .filter(|(_, (opened, _))| !opened.settled)
            .map(|(id, _)| *id)
            .collect();
        if let Some(id) = self.id()
            && !check.contains(&id)
        {
            check.push(id);
        }
        Some(Read {
            query: self.search.borrow().raw_text().trim().to_lowercase(),
            epoch: self.epoch,
            scope: self.scope,
            snapshot,
            root: self.root,
            filter: self.filter,
            first: self.first,
            size: self.size,
            menu: match self.menu {
                Some(Menu::Bot(bot)) if self.frozen.is_none() => Some(bot),
                _ => None,
            },
            check,
            seek: self.seek,
            attached: self.attached,
            seen: self.seen.clone(),
        })
    }

    fn send(&mut self, job: Job) -> bool {
        if self.worker.is_none() {
            self.worker = Worker::start();
        }
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.tx.try_send(job).is_ok())
    }

    fn refresh(&self) {
        if let Some(listener) = &self.listener {
            listener.refresh();
        }
    }

    fn fail(&mut self, error: Fault) {
        match error {
            Fault::Problem(problem) => {
                self.direct_clear = None;
                self.problem = Some(problem);
                if matches!(problem, Problem::Denied | Problem::Update) {
                    self.directory = None;
                    self.history = None;
                    self.current = None;
                    self.reset_search();
                    self.rows = None;
                    self.snapshot = None;
                    self.menu = None;
                    self.catalog.clear();
                    self.frozen = None;
                    self.chips.clear();
                }
            }
            Fault::Stale => {
                tracing::info!(target:"koru_bots::queue",epoch=self.epoch,"discarded a stale queue page");
                self.refresh();
            }
            Fault::Already => self.notice = Some(Key::QueueAlready),
            Fault::Refused => self.notice = Some(Key::BotsUnavailable),
        }
        self.reset_controls();
    }

    // The compact host can return to its composer while an answer
    // is outstanding. Collect receipts without starting another read.
    fn drain_replies(&mut self) {
        loop {
            match self.worker.as_ref().map(|worker| worker.rx.try_recv()) {
                Some(Ok(reply)) => self.receive(reply),
                Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    self.worker = None;
                    self.reading = false;
                    self.pending = None;
                    self.copying = None;
                    self.fail(Fault::Problem(Problem::Offline));
                    break;
                }
                _ => break,
            }
        }
    }
    fn tick(&mut self, now: Instant) -> bool {
        if !self.visible {
            return false;
        }
        // A fade frame does not need to poll the worker or re-read the list.
        let mut fading = false;
        if let Some((toast, due)) = &mut self.transition_toast
            && now >= *due
        {
            fading = true;
            if toast.alpha(now).is_none() {
                self.transition_toast = None;
            } else {
                *due = now + Duration::from_millis(16);
            }
            if self.deadline.is_some_and(|due| now < due) {
                return true;
            }
        }
        let revision = self.revision;
        if let Some(update) = self.listener.as_ref().and_then(Listener::take) {
            self.snapshot = update.snapshot;
            self.problem = update.problem;
            if let Some(problem) = update.problem {
                self.epoch += 1;
                self.fail(Fault::Problem(problem));
            } else {
                self.rebase_directory();
                if !self.supports_history() {
                    self.history = None;
                }
                if let Some(history) = &mut self.history {
                    history.refresh();
                    self.opening += 1;
                } else {
                    self.capture_anchor();
                    if self.supports_importance() {
                        // Rebase on page one. The worker follows cursors from
                        // this revision only, including when page two was in flight.
                        self.first = 0;
                    }
                }
                self.invalidate_read();
            }
        }
        if let Some(history) = &mut self.history
            && history.rollover(&self.zone)
        {
            self.opening += 1;
            self.invalidate_read();
        }
        self.drain_replies();
        if self.pending.is_none()
            && self.problem.is_none()
            && self.stamp().is_some()
            && let Some(clear) = self.direct_clear.take()
        {
            self.submit_clear(clear);
        }
        // Give cards and history priority over filling the lower sections.
        if !self.reading
            && self.problem.is_none()
            && let Some(job) = if !self.dirty {
                self.directory_job()
            } else if let Some(history) = &self.history {
                self.stamp().map(|stamp| {
                    Job::History(history.ask(self.scope, self.epoch, stamp, &self.zone))
                })
            } else {
                self.request().map(Job::Read)
            }
        {
            if self.send(job) {
                self.dirty = false;
                self.reading = true;
            } else {
                self.fail(Fault::Problem(Problem::Offline));
            }
        }
        let busy = self.reading || self.pending.is_some() || self.copying.is_some();
        self.deadline = Some(
            now + Duration::from_millis(if self.advancing_frame.is_some() && busy {
                16
            } else if busy || self.snapshot.is_none() {
                45
            } else {
                500
            }),
        );
        fading || self.revision != revision
    }

    fn receive(&mut self, reply: Reply) {
        match reply {
            Reply::Threads(scope, epoch, stamp, result) => {
                self.reading = false;
                if scope != self.scope
                    || self.epoch != epoch
                    || self.stamp() != Some(stamp)
                    || self.directory.is_none()
                {
                    return;
                }
                match result.and_then(|page| self.directory_received(page)) {
                    Ok(()) => {}
                    Err(Fault::Stale) => {
                        // Wait for the Hub to publish a fresh snapshot before trying again.
                        if let Some(d) = &mut self.directory {
                            d.awaiting_refresh = true;
                        }
                        self.fail(Fault::Stale);
                    }
                    Err(Fault::Refused) => self.fail(Fault::Problem(Problem::Offline)),
                    Err(error) => self.fail(error),
                }
            }
            Reply::History(scope, epoch, stamp, result) => {
                self.reading = false;
                if scope != self.scope || self.epoch != epoch || self.stamp() != Some(stamp) {
                    return;
                }
                match result {
                    Ok(data) => self.history_received(data),
                    Err(Fault::Refused) => self.fail(Fault::Problem(Problem::Offline)),
                    Err(error) => self.fail(error),
                }
            }
            Reply::List(scope, epoch, stamp, result) => {
                self.reading = false;
                if scope != self.scope || self.epoch != epoch || self.stamp() != Some(stamp) {
                    return;
                }
                match result {
                    Ok(answer) => self.install(answer),
                    Err(error) => self.fail(error),
                }
            }
            Reply::Receipt(scope, pending, result) => self.receipt(scope, pending, result),
            Reply::Copied(scope, draft_id, success) => {
                self.copying = None;
                if success && let Some(id) = draft_id {
                    let session = self.sessions.get(scope);
                    session.borrow_mut().drafts.remove(&id);
                    session.borrow_mut().retries.remove(&Some(id));
                    if scope == self.scope && self.id() == Some(id) {
                        self.back();
                    }
                } else if !success && scope == self.scope {
                    self.notice = Some(Key::BotsUnavailable);
                }
            }
        }
        self.reset_controls();
    }

    fn bot_waiting(&self, bot: Uuid) -> u64 {
        self.snapshot
            .as_ref()
            .and_then(|s| s.waiting.as_ref())
            .and_then(|r| r.groups.iter().find(|g| g.bot == Some(bot)))
            .map_or(0, |g| total(g.count))
    }

    fn freeze(&mut self, bot: Uuid) {
        let Some(s) = self.snapshot.as_ref() else {
            return;
        };
        let count = self.bot_waiting(bot);
        self.frozen = Some((count, self.catalog.clone(), Clear::all(s, bot)));
    }

    fn install(&mut self, answer: worker::Answer) {
        self.problem = None;
        self.more = answer.more;
        self.rows = Some(answer.rows);
        self.catalog = answer.catalog;
        if let Some(Menu::Bot(bot)) = self.menu
            && self.frozen.is_none()
        {
            self.freeze(bot);
        }
        for chip in &mut self.chips {
            chip.count = 0;
        }
        for chip in answer.chips {
            if let Some(prior) = self.chips.iter_mut().find(|c| c.filter == chip.filter) {
                *prior = chip;
            } else {
                self.chips.push(chip);
            }
        }
        if let Some(current) = &mut self.current
            && let Some(level) = answer.levels.get(&current.id())
        {
            current.card.address.order.level = *level;
        }
        for (id, (card, _)) in &mut self.session.borrow_mut().drafts {
            if let Some(level) = answer.levels.get(id) {
                card.card.address.order.level = *level;
            }
        }
        for id in answer.missing {
            self.settled(id);
        }
        if let Some((thread, id)) = self.attached
            && self.seek.is_some()
            && answer
                .found
                .as_ref()
                .is_none_or(|o| o.id() != id || o.card.address.thread != thread)
        {
            // Settled elsewhere between the click and the read. A local
            // draft is still available, strictly for Copy or Discard.
            let local = self
                .session
                .borrow()
                .drafts
                .get(&id)
                .filter(|(o, _)| o.card.address.thread == thread)
                .map(|(o, _)| o.clone());
            if let Some(mut opened) = local {
                self.settled(id);
                opened.settled = true;
                self.seek = None;
                self.select(opened);
            } else {
                self.back();
            }
            return;
        }
        if answer.gone {
            self.notice = Some(Key::QueueAlready);
        }
        if let Some(card) = answer.found {
            self.seek = None;
            if self.transition.is_some() && self.filter.is_none() {
                let a = card.card.address;
                self.filter = match self.root {
                    Some(bot) => Some(a.routine.map(Filter::Routine).unwrap_or(Filter::Chats(bot))),
                    None if a.room => Some(Filter::Room(a.thread)),
                    None => a.bot.map(Filter::ListedBot),
                };
            }
            self.select(card);
            self.show_transition();
        } else if answer.ended {
            let completed = self.current.take();
            self.inputs = vec![self.search.clone()];
            self.scroll = 0.;
            self.first = 0;
            if let Some(filter) = self.filter.take() {
                self.previous_cards.clear();
                // The selected chip ran out. Continue through the entry set
                // once, from the top, skipping every id already seen.
                let name = self
                    .chips
                    .iter()
                    .find(|c| c.filter == filter)
                    .map(|c| c.label.clone())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| match filter {
                        Filter::Room(thread) => completed
                            .as_ref()
                            .filter(|o| o.card.address.thread == thread)
                            .map(|o| o.card.item.name.clone())
                            .filter(|name| !name.trim().is_empty()),
                        _ => None,
                    })
                    .unwrap_or_else(|| {
                        t(
                            crate::format::lang(),
                            match filter {
                                Filter::Room(_) => Key::QueueRoom,
                                Filter::Chats(_) => Key::ChatsTitle,
                                _ => Key::QueueAll,
                            },
                        )
                        .to_owned()
                    });
                self.transition = Some((name, self.rows.as_ref().map_or(0, |r| total(r.total))));
                self.seek = Some(Seek { start: None });
                self.rows = None;
                self.invalidate_read();
            } else {
                self.seek = None;
                self.ended = true;
                self.show_transition();
                self.entrance = None;
                self.focus = Some(Action::Start);
            }
        }
    }

    fn settled(&mut self, id: CardId) {
        self.previous_cards.retain(|&card| card != id);
        if let Some(current) = self.current.as_mut().filter(|c| c.id() == id) {
            current.settled = true;
        }
        if let Some((opened, _)) = self.session.borrow_mut().drafts.get_mut(&id) {
            opened.settled = true;
        }
    }

    pub(crate) fn take_target(&mut self) -> Option<Target> {
        self.target.take()
    }
}
