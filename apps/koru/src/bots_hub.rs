// SPDX-License-Identifier: MPL-2.0

//! One process reader for the Bots roster, queue and assignment clock.
//! Only the worker owns the gateway, snapshots and hidden-listener books.
//! Each window has a private one-slot mailbox. Dropping it ends that visit:
//! a late reply can never become the first answer of a later visit.

// The switch controls individual reads independently of the tracing filter.
macro_rules! hub_debug {
    ($($fields:tt)*) => {
        if $crate::bots_hub::debug_enabled() {
            tracing::info!(target: "koru::bots_hub", $($fields)*);
        }
    };
}

fn debug_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| koru_env::switch(koru_env::name::KORU_BOTS_DEBUG))
}

mod marks;
pub(crate) use marks::summarize as summarize_group;
#[cfg(test)]
mod tests;
mod worker;

use crate::bots::link::Listing;
use koru_ai_core::{
    WorkspaceId,
    bots::{
        Bot, BotActivityPage, BotCreation,
        queue::{self, Stamp},
    },
};
use marks::Book;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) struct Scope {
    /// Agent account generation. A switch ends the previous owner's visits.
    pub owner: u64,
    pub profile: Uuid,
    pub workspace: WorkspaceId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Problem {
    Offline,
    Denied,
    Older,
    Update,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Features {
    pub create_room: bool,
    pub importance: bool,
    pub history: bool,
    pub scope: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Clock {
    stamp: Option<Stamp>,
    supports_queue: bool,
    supports_threads: bool,
    features: Features,
}

pub(crate) struct Snapshot {
    /// The service returns the count with the first In progress page.
    /// Only requested while a directory needs that count.
    pub progress: Option<koru_ai_core::bots::threads::Page>,
    pub features: Features,
    pub bots: Vec<Bot>,
    pub activity: BotActivityPage,
    pub rooms: Vec<koru_ai_core::bots::references::RoomThread>,
    pub archived_rooms: Vec<koru_ai_core::bots::references::RoomThread>,
    /// Only published Bot replies advance these positions. A Room's own
    /// updated_at_ms may also advance on a rename or a person's message.
    pub room_replies: Vec<(koru_ai_core::ChatId, u64)>,
    pub creations: Listing<BotCreation>,
    /// An old gateway can still list ordinary Bots, but cannot say that
    /// there is no waiting work.
    pub waiting: Option<queue::Rows>,
}

/// The native host needs a reply position even if this thread is outside
/// every visible page. This is only an arrival, never the held mark set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wake {
    Card,
    Reply { thread: Uuid, position: u64 },
    DuringBaseline,
    Incomplete,
    Unavailable,
}

#[derive(Clone, Default)]
pub(crate) struct Update {
    pub features: Features,
    pub revision: Option<Stamp>,
    pub snapshot: Option<Arc<Snapshot>>,
    pub instruction_pages: Option<Arc<std::collections::HashSet<Uuid>>>,
    pub problem: Option<Problem>,
    pub wake: Option<Wake>,
}

/// A pill needs the shared clock, never a list read of its own.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Interest {
    Clock,
    Instructions,
    List,
    Directory,
}

type Id = u64;
type Mail = Arc<Mutex<Option<Update>>>;

pub(crate) struct Listener {
    id: Id,
    pub scope: Scope,
    tx: mpsc::Sender<Command>,
    mail: Mail,
}

impl Listener {
    pub(crate) fn listen(scope: Scope, interest: Interest) -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        static HUB: OnceLock<Option<mpsc::Sender<Command>>> = OnceLock::new();
        let tx = HUB.get_or_init(worker::start).as_ref()?;
        Self::join(tx.clone(), scope, interest)
    }

    fn join(tx: mpsc::Sender<Command>, scope: Scope, interest: Interest) -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mail = Mail::default();
        tx.send(Command::Join(scope, id, interest, mail.clone()))
            .ok()?;
        Some(Self {
            id,
            scope,
            tx,
            mail,
        })
    }

    pub(crate) fn take(&self) -> Option<Update> {
        self.mail.try_lock().ok()?.take()
    }

    /// A confirmed local command can require a new roster even before the
    /// next revision arrives. The worker folds simultaneous requests together.
    pub(crate) fn refresh(&self) {
        let _ = self.tx.send(Command::Refresh(self.scope, self.id));
    }

    /// Capture exactly the groups the person saw. Never infer the baseline
    /// from a later answer on the reader. Used by the floating hosts.
    #[allow(dead_code)]
    pub(crate) fn hide(&self, groups: Groups, shown: &queue::Rows) {
        let observed = marks::digests(&shown.groups, |_| true);
        let _ = self
            .tx
            .send(Command::Hide(self.scope, self.id, groups, observed));
    }

    pub(crate) fn park(&mut self, away: bool) {
        // A fresh mailbox on return excludes queued snapshots from the old
        // visit. Only the wake decision may cross this boundary.
        let next = (!away).then(|| {
            self.mail = Mail::default();
            self.mail.clone()
        });
        let _ = self.tx.send(Command::Park(self.scope, self.id, next));
    }
    pub(crate) fn regroup(&self, groups: Groups) {
        let _ = self.tx.send(Command::Regroup(self.scope, self.id, groups));
    }
    pub(crate) fn show(&self) {
        let _ = self.tx.send(Command::Show(self.scope, self.id));
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Leave(self.scope, self.id));
    }
}

/// The shared listener follows newly created groups too. It excludes
/// precisely the items with independent listeners, never the no-lead group.
#[allow(dead_code)]
pub(crate) enum Groups {
    One(Option<Uuid>),
    SharedExcept(Vec<Uuid>),
}

impl Groups {
    pub(crate) fn includes(&self, bot: Option<Uuid>) -> bool {
        match self {
            Self::One(wanted) => *wanted == bot,
            Self::SharedExcept(own) => bot.is_none_or(|id| !own.contains(&id)),
        }
    }
}

enum Command {
    Join(Scope, Id, Interest, Mail),
    Refresh(Scope, Id),
    Hide(Scope, Id, Groups, marks::Digests),
    Regroup(Scope, Id, Groups),
    Park(Scope, Id, Option<Mail>),
    Show(Scope, Id),
    Leave(Scope, Id),
}

fn instruction_pages(scope: Scope, bots: &[Bot]) -> std::collections::HashSet<Uuid> {
    bots.iter()
        .filter(|bot| bot.home_workspace == scope.workspace)
        .filter_map(|bot| bot.summary.as_ref()?.generated_instructions)
        .map(|id| id.as_uuid())
        .collect()
}

trait Reader {
    fn signal(&mut self) -> Result<Clock, Problem>;
    fn instruction_pages(
        &mut self,
        scope: Scope,
    ) -> Result<std::collections::HashSet<Uuid>, Problem>;
    fn summary(&mut self, scope: Scope, clock: Clock, directory: bool)
    -> Result<Snapshot, Problem>;
    fn marks(&mut self, ask: queue::Marks) -> Result<queue::MarksPage, Problem>;
}

#[derive(Default)]
struct Visit {
    listeners: HashMap<Id, (Interest, Mail)>,
    parked: std::collections::HashSet<Id>,
    clock: Option<Clock>,
    snapshot: Option<Arc<Snapshot>>,
    instruction_pages: Option<Arc<std::collections::HashSet<Uuid>>>,
    problem: Option<Problem>,
    dirty: bool,
    book: Book,
}

impl Visit {
    fn active(&self) -> bool {
        self.listeners.len() > self.parked.len()
    }

    fn listening(&self) -> bool {
        self.active()
            && self
                .listeners
                .values()
                .any(|(interest, _)| matches!(interest, Interest::List | Interest::Directory))
    }

    fn publish(&self, id: Id, wake: Option<Wake>) {
        let Some((interest, mail)) = self.listeners.get(&id) else {
            return;
        };
        // Returning from another workspace replaces the consumer's mailbox
        // before the reader can finish an in-flight read. Save its wake for
        // Park to forward, but never retain an old snapshot across that switch.
        if self.parked.contains(&id) || Arc::strong_count(mail) == 1 {
            if wake.is_some() {
                *mail.lock().unwrap_or_else(|e| e.into_inner()) = Some(Update {
                    wake,
                    ..Default::default()
                });
            } else {
                hub_debug!(id, "discarded late answer for a retired visit");
            }
            return;
        }
        let mut slot = mail.lock().unwrap_or_else(|e| e.into_inner());
        *slot = Some(Update {
            features: self.clock.map(|c| c.features).unwrap_or_default(),
            revision: self.clock.and_then(|clock| clock.stamp),
            instruction_pages: self.instruction_pages.clone(),
            snapshot: if matches!(interest, Interest::List | Interest::Directory) {
                self.snapshot.clone()
            } else {
                None
            },
            problem: self.problem,
            // Coalesce frames without losing a wake that has not been taken.
            wake: wake.or_else(|| slot.as_ref().and_then(|prior| prior.wake)),
        });
    }

    fn deliver(&self, woken: &[(Id, Wake)]) {
        for &id in self.listeners.keys() {
            self.publish(
                id,
                woken
                    .iter()
                    .find_map(|&(key, reason)| (key == id).then_some(reason)),
            );
        }
    }

    fn fail(&mut self, problem: Problem) {
        let changed = self.problem != Some(problem);
        self.problem = Some(problem);
        self.dirty = true;
        if matches!(problem, Problem::Denied | Problem::Update) {
            self.snapshot = None;
            self.instruction_pages = None;
            self.clock = None;
            let woken = self.book.release();
            if changed || !woken.is_empty() {
                self.deliver(&woken);
            }
        } else if changed {
            self.deliver(&[]);
        }
    }

    fn read(&mut self, scope: Scope, clock: Clock, reader: &mut impl Reader) {
        let changed = self.clock != Some(clock) || self.dirty;
        if !changed && !self.book.pending() {
            return;
        }
        if changed && self.listening() {
            let start = Instant::now();
            let directory = clock.supports_threads
                && clock.supports_queue
                && self
                    .listeners
                    .values()
                    .any(|(i, _)| *i == Interest::Directory);
            let snapshot = match reader.summary(scope, clock, directory) {
                Ok(snapshot) if clock.matches(&snapshot, directory) => snapshot,
                Ok(_) => {
                    hub_debug!(?scope, expected = ?clock.stamp, "discarded mismatched Waiting page");
                    // The engine advanced between the signal and Waiting.
                    self.fail(Problem::Offline);
                    return;
                }
                Err(problem) => {
                    self.fail(problem);
                    return;
                }
            };
            hub_debug!(?scope, revision = ?clock.stamp,
                listeners = self.listeners.len(), bots = snapshot.bots.len(),
                elapsed_us = start.elapsed().as_micros() as u64, "read Bots snapshot");
            self.instruction_pages = Some(Arc::new(instruction_pages(scope, &snapshot.bots)));
            self.snapshot = Some(Arc::new(snapshot));
        } else if changed
            && self
                .listeners
                .values()
                .any(|(i, _)| *i == Interest::Instructions)
        {
            match reader.instruction_pages(scope) {
                Ok(pages) => self.instruction_pages = Some(Arc::new(pages)),
                Err(problem) => {
                    self.fail(problem);
                    return;
                }
            }
        } else if changed {
            self.instruction_pages = None;
        }
        self.clock = Some(clock);
        self.problem = (!clock.supports_queue).then_some(Problem::Older);
        self.dirty = false;
        let woken = match self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.waiting.as_ref())
        {
            Some(page) => match self.book.refresh(scope.workspace, page, reader) {
                Ok(woken) => woken,
                Err(problem @ (Problem::Denied | Problem::Update)) => {
                    self.fail(problem);
                    return;
                }
                Err(_) => {
                    // The next tick probes the clock before beginning again.
                    self.book.failed()
                }
            },
            None => self.book.release(),
        };
        if changed || !woken.is_empty() {
            self.deliver(&woken);
        }
    }
}

#[derive(Default)]
struct BotsHub {
    visits: HashMap<Scope, Visit>,
}

impl BotsHub {
    /// True only when a read is due now. A later window joining a ready
    /// snapshot receives the very same Arc without asking for another read.
    fn command(&mut self, command: Command) -> bool {
        match command {
            Command::Join(scope, id, interest, mail) => {
                let visit = self.visits.entry(scope).or_default();
                visit.listeners.insert(id, (interest, mail));
                if visit.clock.is_some() || visit.problem.is_some() {
                    visit.publish(id, None);
                }
                if (matches!(interest, Interest::List | Interest::Directory)
                    && visit.snapshot.is_none())
                    || (interest == Interest::Instructions && visit.instruction_pages.is_none())
                    || (interest == Interest::Directory
                        && visit
                            .clock
                            .is_some_and(|c| c.supports_threads && c.supports_queue)
                        && visit
                            .snapshot
                            .as_ref()
                            .is_some_and(|s| s.progress.is_none()))
                {
                    visit.dirty = true;
                }
                hub_debug!(
                    ?scope,
                    id,
                    listeners = visit.listeners.len(),
                    "listener joined"
                );
                visit.clock.is_none() || visit.dirty
            }
            Command::Leave(scope, id) => {
                if let Some(visit) = self.visits.get_mut(&scope) {
                    visit.listeners.remove(&id);
                    visit.parked.remove(&id);
                    visit.book.show(id);
                    if !visit.listening() {
                        visit.snapshot = None;
                    }
                    hub_debug!(
                        ?scope,
                        id,
                        listeners = visit.listeners.len(),
                        "listener left"
                    );
                    if visit.listeners.is_empty() {
                        self.visits.remove(&scope);
                    }
                }
                false
            }
            Command::Refresh(scope, id) => {
                if let Some(visit) = self.visits.get_mut(&scope)
                    && visit.listeners.contains_key(&id)
                {
                    visit.dirty = true;
                    return true;
                }
                false
            }
            Command::Hide(scope, id, groups, observed) => {
                if let Some(visit) = self.visits.get_mut(&scope)
                    && visit.listeners.contains_key(&id)
                {
                    visit.book.hide(id, groups, observed);
                    return true;
                }
                false
            }
            Command::Regroup(scope, id, groups) => {
                if let Some(visit) = self.visits.get_mut(&scope) {
                    visit.book.regroup(id, groups);
                }
                false
            }
            Command::Park(scope, id, next) => {
                if let Some(visit) = self.visits.get_mut(&scope)
                    && let Some((_, slot)) = visit.listeners.get_mut(&id)
                {
                    if let Some(mail) = next {
                        if let Some(wake) = slot
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .as_ref()
                            .and_then(|u| u.wake)
                        {
                            *mail.lock().unwrap_or_else(|p| p.into_inner()) = Some(Update {
                                wake: Some(wake),
                                ..Default::default()
                            });
                        }
                        *slot = mail;
                        visit.parked.remove(&id);
                        visit.dirty = true;
                        return true;
                    }
                    {
                        let mut pending = slot.lock().unwrap_or_else(|e| e.into_inner());
                        *pending = pending.take().and_then(|u| u.wake).map(|wake| Update {
                            wake: Some(wake),
                            ..Default::default()
                        });
                    }
                    visit.parked.insert(id);
                    if !visit.active() {
                        visit.snapshot = None;
                        visit.dirty = true;
                    }
                }
                false
            }
            Command::Show(scope, id) => {
                if let Some(visit) = self.visits.get_mut(&scope) {
                    visit.book.show(id);
                }
                false
            }
        }
    }

    fn awake(&self) -> bool {
        self.visits.values().any(Visit::active)
    }

    fn tick(&mut self, reader: &mut impl Reader) {
        if !self.awake() {
            return;
        }
        let signal = reader.signal();
        hub_debug!(?signal, visits = self.visits.len(), "read assignment clock");
        for (&scope, visit) in &mut self.visits {
            if !visit.active() {
                continue;
            }
            match signal {
                Ok(clock) => visit.read(scope, clock, reader),
                Err(problem) => visit.fail(problem),
            }
        }
    }
}
