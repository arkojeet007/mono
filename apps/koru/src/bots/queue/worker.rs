// SPDX-License-Identifier: MPL-2.0

//! Only the worker contacts the service. Reads never advance the visible
//! card. A write retains the precise original command until its receipt.
use super::*;
use koru_ai_core::bots::routines::BotRoutineControlAction;
use koru_ai_wire::{bot_routines as r, bot_threads as t};
use koru_delegate_schedule::ScheduleState;
use std::sync::mpsc;

#[derive(Clone)]
pub(super) enum Write {
    Thread(t::Command),
    Routine(r::Command),
    ThenDone {
        first: r::Command,
        done: r::Command,
    },
    Clear {
        clear: Clear,
        scope: Scope,
        include_global: bool,
        batch: Arc<std::sync::OnceLock<Vec<(Uuid, Uuid)>>>,
        pause: Option<r::Command>,
    },
}

#[derive(Clone)]
pub(super) struct Pending {
    pub id: Uuid,
    pub card: Option<CardId>,
    pub opening: u64,
    pub command: Write,
    pub settles: bool,
    pub read: bool,
    /// Shared with the retry retained by this window even after tab close.
    /// Phase two cannot repeat a confirmed save or widen a confirmed clear.
    pub first_done: Arc<std::sync::atomic::AtomicBool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Fault {
    Problem(Problem),
    Stale,
    Already,
    Refused,
}

type Result<T> = std::result::Result<T, Fault>;
type Page = Cards<r::ReviewItem>;

pub(super) trait Service {
    fn routine(&self, command: &r::Command) -> Result<r::Response>;
    fn thread(&self, command: &t::Command) -> Result<t::Response>;
}

fn failure(code: String, retryable: bool) -> Fault {
    match code.as_str() {
        "already_settled" | "question_closed" | "already_answered" => Fault::Already,
        "invalid_cursor" | "stale_cursor" | "stale_revision" => Fault::Stale,
        _ => {
            let problem = Problem::from(crate::bots::link::Failure::Refused(code));
            if problem == Problem::Offline && !retryable {
                Fault::Refused
            } else {
                Fault::Problem(problem)
            }
        }
    }
}

impl Service for koru_api_client::Client {
    fn routine(&self, command: &r::Command) -> Result<r::Response> {
        self.ai()
            .bot_routine(command)
            .map_err(|e| failure(e.code, e.retryable))
    }
    fn thread(&self, command: &t::Command) -> Result<t::Response> {
        self.ai()
            .bot_thread(command)
            .map_err(|e| failure(e.code, e.retryable))
    }
}

impl Pending {
    pub fn run(&self, api: &impl Service) -> Result<()> {
        let request = match &self.command {
            Write::Thread(command) => match (command, api.thread(command)?) {
                (
                    t::Command::Send { thread, .. },
                    t::Response::Accepted {
                        request,
                        thread: got,
                        ..
                    },
                ) if thread.as_uuid() == got => request,
                (
                    t::Command::Answer { question, .. },
                    t::Response::Answered {
                        question: got,
                        request,
                        ..
                    },
                ) if *question == got => request,
                (
                    t::Command::Retry { .. } | t::Command::ContinueRoom { .. },
                    t::Response::Changed { request, .. },
                )
                | (
                    t::Command::Stop { .. } | t::Command::StopRoom { .. },
                    t::Response::Stopped { request, .. },
                ) => request,
                _ => return Err(Fault::Refused),
            },
            Write::Routine(command) => match (command, api.routine(command)?) {
                (
                    r::Command::Enable {
                        routine, enabled, ..
                    },
                    r::Response::Enabled {
                        request, control, ..
                    },
                ) if control.schedule_id.as_uuid() == *routine
                    && matches!(
                        (*enabled, control.action, &control.state),
                        (
                            true,
                            BotRoutineControlAction::Enable,
                            ScheduleState::Active { .. }
                        ) | (
                            false,
                            BotRoutineControlAction::Pause,
                            ScheduleState::Paused { .. }
                        )
                    ) =>
                {
                    request
                }
                (
                    r::Command::SkipReview { occurrence, .. },
                    r::Response::SkippedReview { request, item, .. },
                ) if item.occurrence == *occurrence => {
                    if item.review.as_deref() != Some("handled") {
                        return Err(Fault::Already);
                    }
                    request
                }
                _ => return Err(Fault::Refused),
            },
            Write::ThenDone { first, done } => {
                if !self.first_done.load(std::sync::atomic::Ordering::Acquire) {
                    let request = match (first, api.routine(first)?) {
                        (
                            r::Command::SaveReview { document, .. },
                            r::Response::SavedReview {
                                request,
                                document: got,
                                ..
                            },
                        ) if *document == got => request,
                        (
                            r::Command::RunNow { routine, .. },
                            r::Response::Started {
                                request,
                                occurrence,
                                ..
                            },
                        ) if occurrence.routine == *routine => request,
                        _ => return Err(Fault::Refused),
                    };
                    if request != self.id {
                        return Err(Fault::Refused);
                    }
                    self.first_done
                        .store(true, std::sync::atomic::Ordering::Release);
                }
                let r::Response::SkippedReview {
                    request: receipt,
                    item,
                    ..
                } = api.routine(done)?
                else {
                    return Err(Fault::Refused);
                };
                if !matches!(done, r::Command::SkipReview { id, occurrence, .. } if *id == receipt && *occurrence == item.occurrence)
                {
                    return Err(Fault::Refused);
                }
                if item.review.as_deref() != Some("handled") {
                    return Err(Fault::Already);
                }
                self.id
            }
            Write::Clear {
                clear,
                scope,
                include_global,
                batch,
                pause,
            } => {
                if !self.first_done.load(std::sync::atomic::Ordering::Acquire) {
                    let bot = BotId::from_uuid(clear.bot);
                    match clear.boundary {
                        Boundary::Sequence(sequence) => {
                            let cmd = r::Command::ClearReviews {
                                id: self.id,
                                bot,
                                routine: clear.routine,
                                through_ms: None,
                                through_sequence: Some(sequence),
                            };
                            let r::Response::ClearedReviews { request, .. } = api.routine(&cmd)?
                            else {
                                return Err(Fault::Refused);
                            };
                            if request != self.id {
                                return Err(Fault::Refused);
                            }
                        }
                        Boundary::Cards(digest) => {
                            if batch.get().is_none() {
                                let ids = clear.capture(api, *scope, *include_global, digest)?;
                                let _ = batch.set(ids);
                            }
                            for &(id, occurrence) in batch.get().ok_or(Fault::Refused)? {
                                let cmd = r::Command::SkipReview {
                                    id,
                                    bot,
                                    occurrence,
                                    done: false,
                                };
                                let r::Response::SkippedReview { request, item, .. } =
                                    api.routine(&cmd)?
                                else {
                                    return Err(Fault::Refused);
                                };
                                if request != id
                                    || item.occurrence != occurrence
                                    || !matches!(
                                        item.review.as_deref(),
                                        Some("skipped" | "handled")
                                    )
                                {
                                    return Err(Fault::Refused);
                                }
                            }
                        }
                    }
                    self.first_done
                        .store(true, std::sync::atomic::Ordering::Release);
                }
                if let Some(command @ r::Command::Enable { id, .. }) = pause {
                    let r::Response::Enabled { request, .. } = api.routine(command)? else {
                        return Err(Fault::Refused);
                    };
                    if request != *id {
                        return Err(Fault::Refused);
                    }
                }
                self.id
            }
        };
        if request == self.id {
            Ok(())
        } else {
            Err(Fault::Refused)
        }
    }
}

impl Clear {
    // Older Pods have no sequence boundary. Verify the entire frozen group
    // before the first write. Retain exact IDs for retries even after a
    // partial success, so a new result can never be swept into the clear.
    fn capture(
        &self,
        api: &impl Service,
        scope: Scope,
        include_global: bool,
        digest: blake3::Hash,
    ) -> Result<Vec<(Uuid, Uuid)>> {
        let mut cursor = None;
        let mut marks = std::collections::BTreeSet::new();
        let mut batch = vec![];
        loop {
            let ask = WaitingCards {
                workspace: scope.workspace,
                include_global,
                filter: Some(Filter::Bot(self.bot)),
                start: None,
                cursor,
            };
            let r::Response::WaitingCards { page } = api.routine(&r::Command::WaitingCards(ask))?
            else {
                return Err(Fault::Refused);
            };
            if cursor.is_some_and(|c| c.stamp != page.stamp)
                || !progress(page.stamp, cursor, page.next)
            {
                return Err(Fault::Stale);
            }
            for card in page.cards {
                let a = card.address;
                if a.bot != Some(self.bot) || !marks.insert(Mark::Card(a.order.id)) {
                    return Err(Fault::Stale);
                }
                if let CardId::Result(id) = a.order.id
                    && self
                        .routine
                        .is_none_or(|routine| a.routine == Some(routine))
                {
                    if a.result_sequence.is_some()
                        || id != card.item.occurrence
                        || a.routine != Some(card.item.routine)
                    {
                        return Err(Fault::Stale);
                    }
                    batch.push((Uuid::new_v4(), id));
                }
            }
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
        let group = crate::bots_hub::summarize_group(Some(self.bot), marks);
        if batch.len() as u64 != self.count || group.cards_digest != digest.to_hex().as_str() {
            return Err(Fault::Stale);
        }
        Ok(batch)
    }
}

pub(super) struct Read {
    pub query: String,
    pub epoch: u64,
    pub scope: Scope,
    pub snapshot: Arc<Snapshot>,
    pub root: Option<Uuid>,
    pub menu: Option<Uuid>,
    pub filter: Option<Filter>,
    pub first: usize,
    pub size: usize,
    pub check: Vec<CardId>,
    pub seek: Option<Seek>,
    pub attached: Option<(Uuid, CardId)>,
    pub seen: HashSet<CardId>,
}

pub(super) struct Answer {
    pub rows: Rows,
    pub chips: Vec<Chip>,
    pub catalog: Vec<RoutineCount>,
    pub missing: HashSet<CardId>,
    pub levels: HashMap<CardId, Level>,
    pub found: Option<Opened>,
    pub ended: bool,
    pub more: bool,
    pub gone: bool,
}

// Waiting collapses a routine's results into one row. Questions from
// that same routine are still individual cards.
#[derive(Default)]
struct Matches {
    results: HashSet<Uuid>,
    cards: HashSet<CardId>,
}

impl Matches {
    fn contains(&self, a: Address) -> bool {
        self.cards.contains(&a.order.id)
            || (a.order.to_read && a.routine.is_some_and(|id| self.results.contains(&id)))
    }
}

fn matches_query(row: &Row, snapshot: &Snapshot, query: &str) -> bool {
    let contains = |s: &str| s.to_lowercase().contains(query);
    let a = row.first;
    query.is_empty()
        || contains(&row.title)
        || (matches!(a.order.id, CardId::Question(_)) && contains(&row.preview))
        || if a.room {
            snapshot
                .rooms
                .iter()
                .any(|r| r.thread == a.thread && contains(&r.title))
        } else {
            snapshot
                .bots
                .iter()
                .any(|b| Some(b.id.as_uuid()) == a.bot && contains(&b.config.name))
        }
}

fn include(count: &mut Count, row: &Row) {
    if row.first.order.to_read {
        count.to_read += row.count;
    } else {
        count.to_answer += row.count;
    }
}

impl QueueView {
    // The Hub normally has the whole list. Project it immediately, without
    // clearing the header or waiting for a Pod round trip on each click.
    pub(super) fn refresh_selection(&mut self) {
        self.invalidate_read();
        self.deadline = Some(Instant::now());
        if self.root.is_some() || self.seek.is_some() {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(base) = snapshot.waiting.as_ref().filter(|r| r.next.is_none()) else {
            return;
        };
        let query = self.search.borrow().raw_text().trim().to_lowercase();
        let same_revision = self.rows.as_ref().is_some_and(|r| r.stamp == base.stamp);
        let mut rows = base.clone();
        rows.total = Count::default();
        rows.rows.retain(|row| {
            let a = row.first;
            let selected = match self.filter {
                None => true,
                Some(Filter::ListedBot(id)) => !a.room && a.bot == Some(id),
                Some(Filter::Room(id)) => a.room && a.thread == id,
                Some(Filter::Routine(id)) => a.routine == Some(id),
                Some(Filter::Chats(id)) => a.bot == Some(id) && a.routine.is_none(),
                Some(Filter::Bot(id)) => a.bot == Some(id),
            };
            if selected && matches_query(row, snapshot, &query) {
                include(&mut rows.total, row);
                true
            } else {
                false
            }
        });
        self.rows = Some(rows);
        self.more = false;
        if same_revision && self.session.borrow().drafts.is_empty() {
            self.dirty = false;
        }
    }
}

impl Read {
    fn stamp(&self) -> Stamp {
        self.snapshot
            .waiting
            .as_ref()
            .expect("queue-capable snapshot")
            .stamp
    }

    fn cards(
        &self,
        api: &impl Service,
        filter: Option<Filter>,
        start: Option<CardId>,
        cursor: Option<Cursor>,
    ) -> Result<Page> {
        let ask = WaitingCards {
            include_global: self.stamp().membership.is_some(),
            workspace: self.scope.workspace,
            filter,
            start,
            cursor,
        };
        let r::Response::WaitingCards { page } = api.routine(&r::Command::WaitingCards(ask))?
        else {
            return Err(Fault::Refused);
        };
        if page.stamp != self.stamp() || !progress(self.stamp(), cursor, page.next) {
            return Err(Fault::Stale);
        }
        Ok(page)
    }

    /// Retain only the requested viewport of rows. For a Bot menu collect
    /// whole-set Routine shares across row pages, including deleted Routines.
    fn rows(
        &self,
        api: &impl Service,
        filter: Option<Filter>,
        catalog: bool,
    ) -> Result<(Rows, bool, Matches)> {
        let search = !self.query.is_empty() && !catalog && filter == self.filter;
        let mut matches = Matches::default();
        let mut cursor = None;
        let mut result: Option<Rows> = None;
        let mut index = 0;
        let mut routines = HashSet::new();
        let mut more = false;
        loop {
            let page = if filter.is_none() && cursor.is_none() && self.seek.is_none() {
                self.snapshot.waiting.as_ref().unwrap().clone()
            } else {
                let ask = Waiting {
                    include_global: self.stamp().membership.is_some(),
                    workspace: self.scope.workspace,
                    filter,
                    cursor,
                };
                let r::Response::Waiting { page } = api.routine(&r::Command::Waiting(ask))? else {
                    return Err(Fault::Refused);
                };
                page
            };
            if page.stamp != self.stamp() || !progress(self.stamp(), cursor, page.next) {
                return Err(Fault::Stale);
            }
            cursor = page.next;
            let out = result.get_or_insert_with(|| Rows {
                stamp: page.stamp,
                total: if search { Count::default() } else { page.total },
                groups: page.groups,
                listed: page.listed,
                routines: Vec::new(),
                rows: Vec::new(),
                next: None,
            });
            for row in page.rows {
                if search {
                    if !matches_query(&row, &self.snapshot, &self.query) {
                        continue;
                    }
                    include(&mut out.total, &row);
                    if self.seek.is_some() {
                        if let (true, Some(id)) = (row.first.order.to_read, row.first.routine) {
                            matches.results.insert(id);
                        } else {
                            matches.cards.insert(row.first.order.id);
                        }
                    }
                }
                if index >= self.first {
                    if out.rows.len() < self.size.min(600) {
                        out.rows.push(row);
                    } else {
                        more = true;
                    }
                }
                index += 1;
            }
            out.routines.extend(
                page.routines
                    .into_iter()
                    .filter(|r| routines.insert(r.share.routine)),
            );
            out.next = cursor;
            if cursor.is_none() {
                break;
            }
            if !catalog && !search && out.rows.len() >= self.size.min(600) {
                more = true;
                break;
            }
        }
        Ok((result.unwrap(), more, matches))
    }

    pub(super) fn result_text(api: &impl Service, address: Address) -> Result<String> {
        Self::result_detail(api, address).map(|(text, _)| text)
    }

    fn result_detail(
        api: &impl Service,
        address: Address,
    ) -> Result<(
        String,
        Option<koru_ai_core::bots::routines::RoutineRunReport>,
    )> {
        let CardId::Result(occurrence) = address.order.id else {
            return Err(Fault::Refused);
        };
        let mut text = String::new();
        let bot = BotId::from_uuid(address.bot.ok_or(Fault::Refused)?);
        let mut offset = 0;
        loop {
            let r::Response::Review { detail } = api.routine(&r::Command::Review {
                bot,
                occurrence,
                offset,
            })?
            else {
                return Err(Fault::Refused);
            };
            if detail.bot != bot.as_uuid()
                || detail.item.occurrence != occurrence
                || detail.offset != offset
            {
                return Err(Fault::Refused);
            }
            text.push_str(&detail.text);
            let Some(next) = detail.next else {
                return Ok((text, detail.run));
            };
            if next <= offset {
                return Err(Fault::Refused);
            }
            offset = next;
        }
    }

    fn open(&self, api: &impl Service, card: Card<r::ReviewItem>) -> Result<Opened> {
        let (text, run) = if matches!(card.address.order.id, CardId::Result(_)) {
            Self::result_detail(api, card.address)?
        } else {
            (card.item.preview.clone(), None)
        };
        Ok(Opened {
            card,
            text,
            run: run.map(Into::into),
            settled: false,
        })
    }

    pub fn run(&self, api: &impl Service) -> Result<Answer> {
        if let Some((thread, id)) = self.attached {
            let page = self.cards(api, None, Some(id), None)?;
            // The normal pass can return a replacement when the anchor
            // disappears. Never hydrate that replacement in a page chat.
            let card = page.cards.into_iter().find(|card| {
                !page.gone && card.address.thread == thread && card.address.order.id == id
            });
            let gone = card.is_none();
            let levels = card
                .as_ref()
                .map(|c| (id, c.address.order.level))
                .into_iter()
                .collect();
            let found = if self.seek.is_some() {
                card.map(|c| self.open(api, c)).transpose()?
            } else {
                None
            };
            return Ok(Answer {
                rows: self.snapshot.waiting.as_ref().ok_or(Fault::Stale)?.clone(),
                levels,
                chips: vec![],
                catalog: vec![],
                // A valid id for another thread is still waiting there.
                missing: if page.gone {
                    HashSet::from([id])
                } else {
                    HashSet::new()
                },
                found,
                ended: false,
                more: false,
                gone,
            });
        }
        let base = self.root.map(Filter::Bot);
        let (base_rows, base_more, base_matches) = self.rows(api, base, self.root.is_some())?;
        let chips = chips(&base_rows, self.root, &self.snapshot);
        let filter = self.filter.or(base);
        let mut catalog = if let Some(bot) = self.menu.filter(|b| Some(*b) != self.root) {
            self.rows(api, Some(Filter::Bot(bot)), true)?.0.routines
        } else {
            base_rows.routines.clone()
        };
        let (rows, more, matches) = if filter == base {
            (base_rows, base_more, base_matches)
        } else {
            self.rows(api, filter, false)?
        };
        for r in &rows.routines {
            if !catalog.iter().any(|e| e.share.routine == r.share.routine) {
                catalog.push(r.clone());
            }
        }
        let mut levels = HashMap::new();
        let mut missing = HashSet::new();
        for id in &self.check {
            let page = self.cards(api, None, Some(*id), None)?;
            if page.gone {
                missing.insert(*id);
            } else if let Some(card) = page.cards.iter().find(|c| c.address.order.id == *id) {
                levels.insert(*id, card.address.order.level);
            }
        }
        let mut answer = Answer {
            rows,
            chips,
            catalog,
            missing,
            levels,
            found: None,
            ended: false,
            more,
            gone: false,
        };
        if let Some(seek) = self.seek {
            let mut cursor = None;
            loop {
                let start = if cursor.is_none() { seek.start } else { None };
                let page = self.cards(api, filter, start, cursor)?;
                answer.gone |= page.gone;
                if let Some(card) = page.cards.into_iter().find(|card| {
                    !self.seen.contains(&card.address.order.id)
                        && (self.query.is_empty() || matches.contains(card.address))
                }) {
                    answer.found = Some(self.open(api, card)?);
                    break;
                }
                cursor = page.next;
                if cursor.is_none() {
                    answer.ended = true;
                    break;
                }
            }
        }
        Ok(answer)
    }
}

fn progress(stamp: Stamp, previous: Option<Cursor>, next: Option<Cursor>) -> bool {
    next.is_none_or(|next| next.stamp == stamp && previous.is_none_or(|old| next.after > old.after))
}

pub(super) enum Job {
    Threads(Scope, u64, Stamp, threads::Threads),
    Read(Read),
    History(history::Ask),
    Write(Scope, Pending),
    // Only copying a recovered draft consumes it. Copying a result never does.
    Copy(Scope, Option<CardId>, String),
}
pub(super) enum Reply {
    Threads(Scope, u64, Stamp, Result<threads::Page>),
    History(Scope, u64, Stamp, Result<history::Data>),
    List(Scope, u64, Stamp, Result<Answer>),
    Receipt(Scope, Pending, Result<()>),
    Copied(Scope, Option<CardId>, bool),
}

pub(super) struct Worker {
    pub tx: mpsc::SyncSender<Job>,
    pub rx: mpsc::Receiver<Reply>,
}
impl Worker {
    pub fn start() -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let (tx, jobs) = mpsc::sync_channel::<Job>(2);
        let (replies, rx) = mpsc::sync_channel(2);
        std::thread::Builder::new()
            .name("waiting-cards".into())
            .spawn(move || {
                let mut client = None;
                while let Ok(job) = jobs.recv() {
                    let reply = if let Job::Copy(scope, id, text) = job {
                        Reply::Copied(scope, id, koru_clipboard::system().set_text(&text).is_ok())
                    } else {
                        let service = client.take().map(Ok).unwrap_or_else(|| {
                            crate::bots::link::connect_checked(
                                crate::search::gateway_root().as_deref(),
                            )
                            .map_err(|e| Fault::Problem(Problem::from(e)))
                        });
                        let api = service.as_ref().map_err(|error| *error);
                        let reply = match job {
                            Job::Threads(scope, epoch, stamp, ask) => Reply::Threads(
                                scope,
                                epoch,
                                stamp,
                                api.and_then(|s| {
                                    let t::Response::Threads { page } =
                                        s.thread(&t::Command::Threads(ask))?
                                    else {
                                        return Err(Fault::Refused);
                                    };
                                    Ok(page)
                                }),
                            ),
                            Job::History(ask) => Reply::History(
                                ask.scope,
                                ask.epoch,
                                ask.stamp,
                                api.and_then(|s| ask.run(s)),
                            ),
                            Job::Read(read) => Reply::List(
                                read.scope,
                                read.epoch,
                                read.stamp(),
                                api.and_then(|s| read.run(s)),
                            ),
                            Job::Write(scope, pending) => {
                                let result = api.and_then(|s| pending.run(s));
                                Reply::Receipt(scope, pending, result)
                            }
                            Job::Copy(..) => unreachable!(),
                        };
                        if matches!(
                            &reply,
                            Reply::History(_, _, _, Ok(_))
                                | Reply::Threads(_, _, _, Ok(_))
                                | Reply::List(_, _, _, Ok(_))
                                | Reply::Receipt(_, _, Ok(()))
                        ) {
                            client = service.ok();
                        }
                        reply
                    };
                    if replies.send(reply).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { tx, rx })
    }
}
