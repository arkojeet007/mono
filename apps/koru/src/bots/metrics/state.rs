// SPDX-License-Identifier: MPL-2.0
use super::*;
use koru_api_client::{Client, GatewayStatus};
use koru_store_core::errors::Code;
use koru_time_zone::SystemZone;
use std::sync::{Arc, mpsc};

pub(super) struct Data {
    pub accounts: accounts::Accounts,
    pub overview: MetricsOverview,
    pub bots: MetricsBotsPage,
    pub routines: Option<MetricsRoutinesPage>,
    pub routine_cursor: Option<MetricsCursor>,
    pub live: MetricsLiveSnapshot,
    pub(super) page: MetricsPageRequest,
    pub zone: SystemZone,
    pub updated: i64,
}
type Target = (RosterBot, Option<ChatId>);
pub(super) struct Live {
    pub snapshot: MetricsLiveSnapshot,
    pub zone: SystemZone,
    pub updated: i64,
}
pub(super) enum Update {
    Live(Box<Live>),
    Ready(Arc<Data>, Option<Target>),
    Retry,
}
type Response = Result<Update, Key>;

// One last successfully displayed page per period, local to this scope.
// A pending sort or page request must never be saved as the displayed page.
struct Saved {
    data: Arc<Data>,
    previous: Vec<Option<MetricsCursor>>,
    routine_previous: Vec<Option<MetricsCursor>>,
    selected: [Option<u64>; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ToolExpansion {
    pub category: Option<usize>,
    pub services: std::collections::BTreeSet<u64>,
}

pub(super) struct State {
    pub cloud_bots: std::collections::BTreeSet<Uuid>,
    pub workspace: WorkspaceId,
    pub scope: MetricsScope,
    pub range: MetricsRange,
    pub data: Option<Arc<Data>>,
    pub preview: Option<Box<Live>>,
    pub notice: Option<Key>,
    pub visible: bool,
    pub next: Instant,
    pub target: Option<Target>,
    pub routine_cursor: Option<MetricsCursor>,
    pub routine_previous: Vec<Option<MetricsCursor>>,
    pub cursor: Option<MetricsCursor>,
    pub previous: Vec<Option<MetricsCursor>>,
    pub selected: [Option<u64>; 3],
    pub expanded: ToolExpansion,
    pub sort: MetricsSort,
    pub descending: bool,
    requester: Uuid,
    seq: u64,
    rx: Option<mpsc::Receiver<Response>>,
    saved: [Option<Saved>; RANGES.len()],
    confirmed: Option<(Arc<Data>, Instant)>,
}

impl State {
    pub fn new(workspace: WorkspaceId, scope: MetricsScope) -> Self {
        Self {
            cloud_bots: Default::default(),
            workspace,
            scope,
            range: MetricsRange::Month,
            visible: false,
            data: None,
            preview: None,
            notice: None,
            next: Instant::now(),
            target: None,
            cursor: None,
            previous: vec![],
            routine_cursor: None,
            routine_previous: vec![],
            selected: [None; 3],
            expanded: ToolExpansion::default(),
            sort: MetricsSort::Tokens,
            descending: true,
            requester: Uuid::new_v4(),
            seq: 0,
            rx: None,
            saved: Default::default(),
            confirmed: None,
        }
    }
    pub fn clear(&mut self) {
        self.saved = Default::default();
        self.expanded = ToolExpansion::default();
        self.confirmed = None;
        self.detach();
    }
    fn detach(&mut self) {
        // Dropping the receiver invalidates every sibling and navigation
        // result from the previous generation, including the status probe.
        self.rx = None;
        self.data = None;
        self.preview = None;
        self.selected = [None; 3];
        self.target = None;
        self.notice = None;
        self.cursor = None;
        self.previous.clear();
        self.routine_previous.clear();
        self.routine_cursor = None;
        self.next = Instant::now();
    }
    pub fn index(&self) -> usize {
        RANGES.iter().position(|r| *r == self.range).unwrap()
    }
    pub fn has_cache(&self) -> bool {
        self.data.is_some() || self.saved.iter().any(Option::is_some)
    }
    pub fn suspend(&mut self) {
        self.confirmed = None;
        self.park();
    }
    fn park(&mut self) {
        let i = self.index();
        if let Some(data) = self.data.take() {
            if data.page.cursor == self.cursor && data.routine_cursor == self.routine_cursor {
                self.saved[i] = Some(Saved {
                    data,
                    previous: std::mem::take(&mut self.previous),
                    routine_previous: std::mem::take(&mut self.routine_previous),
                    selected: self.selected,
                });
            }
        }
        self.detach();
    }
    pub fn select(&mut self, range: MetricsRange) {
        self.park();
        self.range = range;
        let Some(saved) = &self.saved[self.index()] else {
            return;
        };
        let data = &saved.data;
        self.sort = data.page.sort;
        self.descending = data.page.descending;
        self.cursor = data.page.cursor.clone();
        self.routine_cursor = data.routine_cursor.clone();
        self.previous = saved.previous.clone();
        self.routine_previous = saved.routine_previous.clone();
        self.selected = saved.selected;
        // Rapid range switches share the current visible probe. Returning
        // from another tab always waits for fresh workspace authorization.
        let now = chrono::Utc::now().timestamp_millis();
        if let Some((last, until)) = &self.confirmed
            && Instant::now() < *until
            && data.valid(
                last.overview.snapshot.engine_boot,
                last.overview.snapshot.metrics_rev,
                &last.zone,
                now,
            )
            && data.live_current(last.live.metrics_live_rev, now)
            && data.accounts.same_source(&last.accounts)
            && data.accounts.expires.is_none_or(|at| at > now)
        {
            self.data = Some(data.clone());
            self.next = data.deadline(*until);
        }
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.visible.then_some(self.next)
    }
    pub fn tick(&mut self, now: Instant) -> bool {
        if !self.visible {
            return false;
        }
        if let Some(rx) = &self.rx {
            let result = match rx.try_recv() {
                Ok(v) => v,
                Err(mpsc::TryRecvError::Disconnected) => Err(Key::MetricsUnavailable),
                Err(mpsc::TryRecvError::Empty) => {
                    self.next = now + Duration::from_millis(50);
                    return false;
                }
            };
            self.next = now + Duration::from_secs(5);
            match result {
                Ok(Update::Live(live)) => {
                    self.preview = Some(live);
                    self.confirmed = None;
                    self.notice = None;
                    self.next = now + Duration::from_millis(25);
                }
                Ok(Update::Retry) => {
                    // A concurrent write invalidated a sibling. Keep the live
                    // strip and retry the whole report after a short pause.
                    self.rx = None;
                    self.confirmed = None;
                    self.next = now + Duration::from_millis(250);
                    return false;
                }
                Ok(Update::Ready(data, target)) => {
                    self.rx = None;
                    let had_preview = self.preview.take().is_some();
                    if self
                        .cursor
                        .as_ref()
                        .is_some_and(|c| c.snapshot != data.overview.snapshot)
                    {
                        self.previous.clear();
                        self.cursor = None;
                    }
                    if self.routine_cursor != data.routine_cursor {
                        self.routine_previous.clear();
                        self.routine_cursor = None;
                    }
                    let i = self.index();
                    self.saved[i] = None;
                    self.confirmed = Some((data.clone(), self.next));
                    self.next = data.deadline(self.next);
                    let unchanged = self
                        .data
                        .as_ref()
                        .is_some_and(|old| Arc::ptr_eq(old, &data));
                    self.target = target;
                    self.data = Some(data);
                    self.notice = None;
                    return !unchanged || had_preview || self.target.is_some();
                }
                Err(reason) => {
                    self.clear();
                    self.notice = Some(reason);
                    self.next = now + Duration::from_secs(5);
                }
            }
            return true;
        }
        if now >= self.next {
            self.start(None);
        }
        false
    }
    #[cfg(test)]
    pub(super) fn deliver(&mut self, result: Result<Arc<Data>, Key>) -> bool {
        self.receive(result.map(|d| Update::Ready(d, None)))
    }
    #[cfg(test)]
    pub(super) fn receive(&mut self, result: Response) -> bool {
        let (tx, rx) = mpsc::sync_channel(1);
        self.rx = Some(rx);
        assert!(tx.send(result).is_ok());
        self.tick(Instant::now())
    }
    pub fn start(&mut self, open: Option<Action>) {
        if !self.visible {
            return;
        }
        self.seq += 1;
        let job = Job {
            request: MetricsRequest {
                workspace: self.workspace,
                scope: self.scope,
                range: self.range,
                window: chrono::Utc::now().timestamp_millis(),
                requester_id: self.requester,
                request_seq: self.seq,
            },
            prior: self
                .data
                .clone()
                .or_else(|| self.saved[self.index()].as_ref().map(|s| s.data.clone())),
            routine_cursor: self.routine_cursor.clone(),
            cursor: self.cursor.clone(),
            sort: self.sort,
            descending: self.descending,
            open,
        };
        let (tx, rx) = mpsc::sync_channel(2);
        self.rx = Some(rx);
        let resuming = job.prior.is_some() && self.data.is_none();
        self.next = Instant::now() + Duration::from_millis(if resuming { 10 } else { 50 });
        if !cfg!(test) {
            let _ = std::thread::Builder::new()
                .name("koru metrics".into())
                .spawn(move || {
                    let _ = tx.send(job.run(&tx));
                });
        }
    }
}
struct Job {
    request: MetricsRequest,
    prior: Option<Arc<Data>>,
    cursor: Option<MetricsCursor>,
    routine_cursor: Option<MetricsCursor>,
    sort: MetricsSort,
    descending: bool,
    open: Option<Action>,
}

fn probe(client: &Client, ws: WorkspaceId) -> Result<GatewayStatus, Key> {
    let status = client.metrics_status(ws).map_err(|err| match err.code {
        Code::Forbidden => Key::MetricsForbidden,
        Code::InvalidRequest => Key::MetricsInvalidRequest,
        _ => Key::MetricsUnavailable,
    })?;
    if !status
        .capabilities
        .iter()
        .any(|c| c == koru_api_client::BOTS_METRICS_CAPABILITY)
        || status.metrics_supported == Some(false)
    {
        return Err(Key::MetricsUnsupported);
    }
    if status.metrics_supported != Some(true)
        || status.engine_boot.is_none()
        || status.metrics_rev.is_none()
        || status.metrics_live_rev.is_none()
    {
        return Err(Key::MetricsUnavailable);
    }
    Ok(status)
}
impl Job {
    fn run(&self, tx: &mpsc::SyncSender<Response>) -> Response {
        match self.read(tx, true)? {
            Update::Retry if self.open.is_some() => self.read(tx, false),
            other => Ok(other),
        }
    }
    fn read(&self, tx: &mpsc::SyncSender<Response>, reuse: bool) -> Response {
        let client = super::super::link::connect_checked(crate::search::gateway_root().as_deref())
            .map_err(|err| {
                if err.code == Code::Forbidden {
                    Key::MetricsForbidden
                } else {
                    Key::MetricsUnavailable
                }
            })?;
        let status = probe(&client, self.request.workspace)?;
        let zone = SystemZone::detect();
        let boot = status
            .engine_boot
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or(Key::MetricsUnavailable)?;
        let now = self.request.window;
        let rev = status.metrics_rev.ok_or(Key::MetricsUnavailable)?;
        let live_rev = status.metrics_live_rev.ok_or(Key::MetricsUnavailable)?;
        let prior = self
            .prior
            .as_ref()
            .filter(|v| reuse && v.valid(boot, rev, &zone, now));
        if let Some(v) = prior
            && self.open.is_none()
            && v.page.cursor == self.cursor
            && v.routine_cursor == self.routine_cursor
            && v.page.sort == self.sort
            && v.page.descending == self.descending
            && v.live_current(live_rev, now)
            && v.accounts.current(now)
        {
            return Ok(Update::Ready(v.clone(), None));
        }
        let old = prior.map(Arc::as_ref);
        let call = |command| {
            client
                .ai()
                .bots(&command)
                .map_err(|e| match e.code.as_str() {
                    "wrong_owner" | "not_allowed" | "forbidden" | "access_denied" => {
                        if self.request.scope == MetricsScope::Workspace {
                            Key::MetricsForbidden
                        } else {
                            probe(&client, self.request.workspace)
                                .err()
                                .unwrap_or(Key::MetricsTargetUnavailable)
                        }
                    }
                    "invalid_request" | "invalid" => Key::MetricsInvalidRequest,
                    _ => Key::MetricsUnavailable,
                })
        };
        let read_live = |visible_bots, expected_boot: Option<Uuid>| {
            let r = MetricsLiveRequest {
                workspace: self.request.workspace,
                scope: self.request.scope,
                visible_bots,
                requester_id: self.request.requester_id,
                live_seq: self.request.request_seq,
            };
            match call(BotCommand::MetricsLive(r))? {
                BotResponse::MetricsLive(MetricsOutcome::Ready(l))
                    if expected_boot.is_none_or(|id| l.engine_boot == id)
                        && l.live_seq == self.request.request_seq =>
                {
                    Ok(Some(l))
                }
                BotResponse::MetricsLive(MetricsOutcome::StaleSnapshot { .. }) => Ok(None),
                _ => Err(Key::MetricsUnavailable),
            }
        };
        // Both reads use the same worker queue. Ask for the small live
        // snapshot first so a historical scan cannot delay the running count.
        let preview = if old.is_none() {
            let ids = self
                .prior
                .iter()
                .flat_map(|d| d.bots.rows.iter().filter_map(|r| r.bot_id))
                .collect::<Vec<_>>();
            // The gateway probe identifies the desktop engine. A placed
            // Routine has its own engine. Pin every subsequent read to the
            // authenticated live snapshot, including both paged tables.
            let placed = cfg!(all(windows, feature = "cloud-bot-preview"))
                && matches!(self.request.scope, MetricsScope::Routine(_));
            let Some(snapshot) = read_live(ids.clone(), (!placed).then_some(boot))? else {
                return Ok(Update::Retry);
            };
            let live = Live {
                snapshot: snapshot.clone(),
                zone: zone.clone(),
                updated: now,
            };
            if tx.send(Ok(Update::Live(Box::new(live)))).is_err() {
                return Ok(Update::Retry);
            }
            Some((ids, snapshot))
        } else {
            None
        };
        let overview = if let Some(old) = old {
            old.overview.clone()
        } else {
            match call(BotCommand::MetricsOverview(self.request.clone()))? {
                BotResponse::MetricsOverview(MetricsOutcome::Ready(o)) => o,
                BotResponse::MetricsOverview(MetricsOutcome::StaleSnapshot { .. }) => {
                    return Ok(Update::Retry);
                }
                _ => return Err(Key::MetricsUnavailable),
            }
        };
        let s = &overview.snapshot;
        let source_boot = preview.as_ref().map_or(boot, |(_, live)| live.engine_boot);
        if s.engine_boot != source_boot
            || s.workspace != self.request.workspace
            || s.scope != self.request.scope
            || s.range != self.request.range
        {
            return Err(Key::MetricsUnavailable);
        }
        let mut request = self.request.clone();
        request.window = s.window.sample_ms;
        let cursor = self.cursor.clone().filter(|c| c.snapshot == *s);
        let page = MetricsPageRequest {
            request,
            sort: self.sort,
            descending: self.descending,
            cursor: cursor.clone(),
            expected_snapshot: Some(s.clone()),
        };
        let bots = if let Some(old) = old.filter(|o| o.matches(&page)) {
            old.bots.clone()
        } else {
            let b = match call(BotCommand::MetricsBotsPage(page.clone()))? {
                BotResponse::MetricsBotsPage(MetricsOutcome::Ready(b)) => b,
                BotResponse::MetricsBotsPage(MetricsOutcome::StaleSnapshot { .. }) => {
                    return Ok(Update::Retry);
                }
                _ => return Err(Key::MetricsUnavailable),
            };
            if b.snapshot != *s {
                return Err(Key::MetricsUnavailable);
            }
            b
        };
        let routine_cursor = self.routine_cursor.clone().filter(|c| c.snapshot == *s);
        let routines = if !overview.show_routines {
            None
        } else if let Some(old) = old.filter(|o| o.routine_cursor == routine_cursor) {
            old.routines.clone()
        } else {
            let req = MetricsPageRequest {
                cursor: routine_cursor.clone(),
                sort: MetricsSort::Tokens,
                descending: true,
                ..page.clone()
            };
            match call(BotCommand::MetricsRoutinesPage(req))? {
                BotResponse::MetricsRoutinesPage(MetricsOutcome::Ready(r)) if r.snapshot == *s => {
                    Some(r)
                }
                BotResponse::MetricsRoutinesPage(MetricsOutcome::StaleSnapshot { .. }) => {
                    return Ok(Update::Retry);
                }
                _ => return Err(Key::MetricsUnavailable),
            }
        };
        let visible_bots: Vec<_> = bots.rows.iter().filter_map(|r| r.bot_id).collect();
        let live = if let Some(old) = old.filter(|o| {
            o.live_current(live_rev, now)
                && o.bots
                    .rows
                    .iter()
                    .filter_map(|r| r.bot_id)
                    .eq(visible_bots.iter().copied())
        }) {
            old.live.clone()
        } else if let Some((ids, live)) = preview
            && ids == visible_bots
            && s.metrics_rev == rev
            && live
                .next_expiry_ms
                .is_none_or(|at| at > chrono::Utc::now().timestamp_millis())
        {
            live
        } else {
            let Some(l) = read_live(visible_bots, Some(source_boot))? else {
                return Ok(Update::Retry);
            };
            l
        };
        let target = if let Some(Action::Bot(bot_id) | Action::Routine(bot_id, ..)) = self.open {
            let BotResponse::Bot { bot } = call(BotCommand::Read { bot_id })? else {
                return Err(Key::MetricsTargetUnavailable);
            };
            if bot.id != bot_id
                || bot.home_workspace != s.workspace
                || bot.lifecycle != BotLifecycle::Active
            {
                return Err(Key::MetricsTargetUnavailable);
            }
            let chat = if let Some(Action::Routine(_, schedule, chat)) = self.open {
                use koru_ai_core::bots::routines::RoutineDetailLive;
                use koru_api_client::bot_routines::{Command, Response};
                let reply = client
                    .ai()
                    .bot_routine(&Command::History {
                        bot: bot_id,
                        routine: schedule.as_uuid(),
                        before: None,
                    })
                    .map_err(|e| match e.code.as_str() {
                        "not_found" | "wrong_owner" | "forbidden" | "not_allowed" => {
                            probe(&client, s.workspace)
                                .err()
                                .unwrap_or(Key::MetricsTargetUnavailable)
                        }
                        _ => Key::MetricsUnavailable,
                    })?;
                let Response::History { snapshot } = reply else {
                    return Err(Key::MetricsTargetUnavailable);
                };
                if snapshot.thread != chat
                    || snapshot.detail.bot_id != bot_id
                    || snapshot.detail.schedule_id != schedule
                    || !matches!(snapshot.detail.live, RoutineDetailLive::Current { .. })
                {
                    return Err(Key::MetricsTargetUnavailable);
                }
                Some(chat)
            } else {
                None
            };
            Some((bot.into(), chat))
        } else {
            None
        };
        let roster = if let Some(old) = old {
            old.accounts.roster.clone()
        } else {
            let BotResponse::List { bots } = call(BotCommand::List {
                include_global: false,
                workspace: s.workspace,
            })?
            else {
                return Err(Key::MetricsUnavailable);
            };
            bots.into_iter()
                .filter(|b| b.lifecycle == BotLifecycle::Active && b.home_workspace == s.workspace)
                .map(|b| (b.id, b.config.model.provider.as_str().to_owned()))
                .collect()
        };
        let accounts = accounts::Accounts::refresh(
            old.map(|o| &o.accounts),
            roster,
            &overview.by_provider_account,
            now,
        );
        Ok(Update::Ready(
            Arc::new(Data {
                accounts,
                overview,
                bots,
                routines,
                routine_cursor,
                live,
                zone,
                updated: now,
                page,
            }),
            target,
        ))
    }
}
impl Data {
    fn valid(&self, boot: Uuid, rev: u64, zone: &SystemZone, now: i64) -> bool {
        let s = &self.overview.snapshot;
        s.engine_boot == boot
            && s.metrics_rev == rev
            && &self.zone == zone
            && now >= self.updated
            && self
                .overview
                .next_window_expiry_ms
                .is_none_or(|at| now < at)
    }
    fn live_current(&self, rev: u64, now: i64) -> bool {
        self.live.metrics_live_rev == rev && self.live.next_expiry_ms.is_none_or(|at| now < at)
    }
    fn deadline(&self, mut next: Instant) -> Instant {
        let now = Instant::now();
        let wall = chrono::Utc::now().timestamp_millis();
        for at in [
            self.accounts.expires,
            self.overview.next_window_expiry_ms,
            self.live.next_expiry_ms,
        ]
        .into_iter()
        .flatten()
        {
            let wait = at.saturating_sub(wall).clamp(50, 5000);
            next = next.min(now + Duration::from_millis(wait as u64));
        }
        next
    }
    fn matches(&self, p: &MetricsPageRequest) -> bool {
        self.page.sort == p.sort
            && self.page.descending == p.descending
            && self.page.cursor == p.cursor
    }
}
