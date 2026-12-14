// SPDX-License-Identifier: MPL-2.0
//! The actor owns leases on replies, never a historical scan. A job is pinned
//! to the revisions observed before dispatch and checked again after reading.
use super::{Arc, Database, Error, Reply, Uuid, mpsc, now_ms};
use crate::{
    messages::Person,
    metrics as data,
    person::{self, Query},
};
use koru_ai_core::bots::*;
use koru_time_zone::SystemZone;
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

type Answer = Result<person::Reply, Error>;
#[cfg(test)]
mod tests;
type Respond = mpsc::SyncSender<Reply>;
struct Job {
    id: u64,
    who: Person,
    query: Query,
    boot: Uuid,
    rev: u64,
    slots: (u32, u32),
    cancel: AtomicBool,
}
impl Job {
    fn key(&self) -> (Uuid, u64, bool) {
        match &self.query {
            Query::MetricsLive(r) => (r.requester_id, r.live_seq, true),
            _ => {
                let r = self.request();
                (r.requester_id, r.request_seq, false)
            }
        }
    }
    fn request(&self) -> &MetricsRequest {
        match &self.query {
            Query::MetricsOverview(r) => r,
            Query::MetricsBotsPage(p) | Query::MetricsRoutinesPage(p) => &p.request,
            _ => unreachable!(),
        }
    }
    fn pinned(&self) -> bool {
        matches!(&self.query,Query::MetricsBotsPage(p)|Query::MetricsRoutinesPage(p) if p.cursor.is_some()||p.expected_snapshot.is_some())
    }
    fn validate(&self) -> Result<bool, Error> {
        let p = match &self.query {
            Query::MetricsLive(r) => {
                return if r.visible_bots.len() <= 64 {
                    Ok(true)
                } else {
                    Err(Error::InvalidRequest)
                };
            }
            Query::MetricsBotsPage(p) | Query::MetricsRoutinesPage(p) => p,
            _ => return Ok(true),
        };
        if let Some(cur) = &p.cursor
            && ((cur.table == MetricsTable::Bots)
                != matches!(self.query, Query::MetricsBotsPage(_))
                || cur.sort != p.sort
                || cur.descending != p.descending
                || p.expected_snapshot
                    .as_ref()
                    .is_some_and(|s| s != &cur.snapshot))
        {
            return Err(Error::InvalidRequest);
        }
        if let Some(s) = p
            .expected_snapshot
            .as_ref()
            .or_else(|| p.cursor.as_ref().map(|c| &c.snapshot))
        {
            let r = &p.request;
            if s.scope != r.scope
                || s.workspace != r.workspace
                || s.range != r.range
                || s.window.sample_ms != r.window
                || s.window.edges.len() > 31
            {
                return Err(Error::InvalidRequest);
            }
            return Ok(s.engine_boot == self.boot && s.metrics_rev == self.rev);
        }
        Ok(true)
    }
}
struct Pending {
    job: Arc<Job>,
    reply: Respond,
    retries: u8,
}
struct Active {
    id: Option<u64>,
    handle: rusqlite::InterruptHandle,
}
pub(super) struct Reader {
    pub rev: u64,
    pub live_rev: u64,
    boot: Uuid,
    slots: (u32, u32),
    next: u64,
    tx: mpsc::SyncSender<Arc<Job>>,
    rx: mpsc::Receiver<(u64, Answer)>,
    pending: BTreeMap<u64, Pending>,
    active: Arc<Mutex<Active>>,
}
fn send(tx: &Respond, answer: Answer) {
    let _ = tx.try_send(answer.map(Reply::Person).unwrap_or_else(Reply::Refused));
}
impl Reader {
    pub fn start(root: &Path, boot: Uuid) -> Result<Self, Error> {
        let mut c = Connection::open_with_flags(
            root.join("bots").join(crate::DATABASE_NAME),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        c.execute_batch("PRAGMA query_only=ON; PRAGMA busy_timeout=2000;")?;
        let active = Arc::new(Mutex::new(Active {
            id: None,
            handle: c.get_interrupt_handle(),
        }));
        let state = active.clone();
        let (tx, jobs) = mpsc::sync_channel::<Arc<Job>>(16);
        let (done, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("koru-bots metrics".into())
            .spawn(move || {
                let mut cache = Cache::default();
                while let Ok(job) = jobs.recv() {
                    {
                        let mut guard = state.lock().unwrap();
                        if job.cancel.load(Ordering::Acquire) {
                            continue;
                        }
                        guard.id = Some(job.id);
                    }
                    let result = cache.answer(&mut c, &job);
                    state.lock().unwrap().id = None;
                    if done.send((job.id, result)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| Error::EngineUnavailable)?;
        Ok(Self {
            rev: 0,
            live_rev: 0,
            boot,
            slots: (0, 0),
            next: 0,
            tx,
            rx,
            pending: BTreeMap::new(),
            active,
        })
    }
    fn stale(&self) -> Answer {
        data::value(MetricsOutcome::<()>::StaleSnapshot {
            engine_boot: self.boot,
            metrics_rev: self.rev,
        })
    }
    pub fn request(&mut self, req: person::Request, reply: Respond) {
        if let Err(error) = req.validate() {
            send(&reply, Err(error));
            return;
        }
        let person::Command::Read { query } = req.command else {
            return;
        };
        let mut job = Job {
            id: 0,
            who: Person {
                owner: req.owner,
                sender: req.sender,
            },
            query,
            boot: self.boot,
            rev: self.rev,
            slots: self.slots,
            cancel: AtomicBool::new(false),
        };
        let (client, seq, live) = job.key();
        if live {
            job.rev = self.live_rev;
        }
        match job.validate() {
            Ok(true) => {}
            Ok(false) => return send(&reply, self.stale()),
            Err(e) => return send(&reply, Err(e)),
        }
        self.pending.retain(|_, p| {
            let (other, n, kind) = p.job.key();
            if kind != live
                || other != client
                || n >= seq
                || p.job.who.owner != job.who.owner
                || p.job.who.sender != job.who.sender
            {
                return true;
            }
            p.job.cancel.store(true, Ordering::Release);
            let guard = self.active.lock().unwrap();
            if guard.id == Some(p.job.id) {
                guard.handle.interrupt();
            }
            send(&p.reply, data::value(MetricsOutcome::<()>::Superseded));
            false
        });
        self.enqueue(job, reply, 0);
    }
    fn enqueue(&mut self, mut job: Job, reply: Respond, retries: u8) {
        self.next += 1;
        job.id = self.next;
        let job = Arc::new(job);
        if self.tx.try_send(job.clone()).is_err() {
            send(&reply, Err(Error::EngineUnavailable));
            return;
        }
        self.pending.insert(
            job.id,
            Pending {
                job,
                reply,
                retries,
            },
        );
    }
    pub fn poll(&mut self, db: &Database, slots: (u32, u32)) {
        let (hist, live) = db.take_metrics_changes();
        self.rev += u64::from(hist);
        self.live_rev += u64::from(live || slots != self.slots);
        self.slots = slots;
        while let Ok((id, result)) = self.rx.try_recv() {
            let Some(Pending {
                job,
                reply,
                retries,
            }) = self.pending.remove(&id)
            else {
                continue;
            };
            let rev = if job.key().2 { self.live_rev } else { self.rev };
            if job.rev == rev {
                send(&reply, result);
            } else if job.pinned() || retries >= 3 {
                send(&reply, self.stale());
            } else {
                self.enqueue(
                    Job {
                        id: 0,
                        who: Person {
                            owner: job.who.owner.clone(),
                            sender: job.who.sender.clone(),
                        },
                        query: job.query.clone(),
                        boot: self.boot,
                        rev,
                        slots,
                        cancel: AtomicBool::new(false),
                    },
                    reply,
                    retries + 1,
                );
            }
        }
    }
}

#[derive(Default)]
struct Cache {
    history: VecDeque<(String, Arc<data::Snapshot>)>,
    live: VecDeque<(String, MetricsLiveRequest, MetricsLiveSnapshot)>,
}

/// The preview clock serializes reads with the single Bot's writes. Keep
/// the same authorization, snapshot validation and paging as the desktop.
#[cfg(all(feature = "guest-qualification", target_os = "linux"))]
pub(crate) struct GuestMetrics {
    boot: Uuid,
    rev: u64,
    live_rev: u64,
    cache: Cache,
}

#[cfg(all(feature = "guest-qualification", target_os = "linux"))]
impl GuestMetrics {
    pub(crate) fn new() -> Self {
        Self {
            boot: Uuid::new_v4(),
            rev: 0,
            live_rev: 0,
            cache: Cache::default(),
        }
    }

    pub(crate) fn answer(&mut self, db: &mut Database, req: person::Request, bot: Uuid) -> Answer {
        req.validate()?;
        let routine =
            crate::cloud_requests::metrics_routine(&req.command).ok_or(Error::NotAllowed)?;
        if !db.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM routines WHERE bot=?1 AND id=?2 AND deleted_at_ms IS NULL)",
            [bot.to_string(), routine.to_string()], |r| r.get::<_,bool>(0)
        )? {
            return Err(Error::NotAllowed);
        }
        let person::Command::Read { query } = req.command else {
            return Err(Error::InvalidRequest);
        };
        let (hist, live) = db.take_metrics_changes();
        self.rev += u64::from(hist);
        self.live_rev += u64::from(live || hist);
        let job = Job {
            id: 0,
            who: Person {
                owner: req.owner,
                sender: req.sender,
            },
            boot: self.boot,
            rev: if matches!(query, Query::MetricsLive(_)) {
                self.live_rev
            } else {
                self.rev
            },
            slots: (
                1,
                u32::from(db.connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM turns WHERE state='running')",
                    [],
                    |r| r.get::<_, bool>(0),
                )?),
            ),
            query,
            cancel: AtomicBool::new(false),
        };
        if !job.validate()? {
            return data::value(MetricsOutcome::<()>::StaleSnapshot {
                engine_boot: self.boot,
                metrics_rev: self.rev,
            });
        }
        self.cache.answer(&mut db.connection, &job)
    }
}
impl Cache {
    fn answer(&mut self, c: &mut Connection, j: &Job) -> Answer {
        let subject = j.who.receipt_subject();
        if let Query::MetricsLive(req) = &j.query {
            let now = now_ms();
            let mut key = req.clone();
            key.live_seq = 0;
            key.requester_id = Uuid::nil();
            let mut result = if let Some((_, _, hit)) = self.live.iter().find(|(who, r, v)| {
                who == &subject
                    && r == &key
                    && v.metrics_live_rev == j.rev
                    && v.next_expiry_ms.is_none_or(|at| now < at)
            }) {
                hit.clone()
            } else {
                let tx = c.transaction()?;
                let v = data::live(&tx, &j.who, req, j.boot, j.rev, j.slots, now)?;
                tx.commit()?;
                self.live.push_front((subject, key, v.clone()));
                self.live.truncate(16);
                v
            };
            result.live_seq = req.live_seq;
            return data::value(MetricsOutcome::Ready(result));
        }
        let req = j.request();
        let position = self.history.iter().position(|(who, s)| {
            let k = &s.overview.snapshot;
            *who == subject
                && k.metrics_rev == j.rev
                && k.workspace == req.workspace
                && k.scope == req.scope
                && k.range == req.range
                && k.window.sample_ms == req.window
        });
        let s = if let Some(i) = position {
            self.history.remove(i).unwrap().1
        } else {
            let tx = c.transaction()?;
            let snapshot = data::history(&tx, &j.who, req, j.boot, j.rev, &SystemZone::detect())?;
            tx.commit()?;
            Arc::new(snapshot)
        };
        self.history.push_front((subject, s.clone()));
        self.history.truncate(16);
        if let Query::MetricsBotsPage(p) | Query::MetricsRoutinesPage(p) = &j.query
            && p.expected_snapshot
                .as_ref()
                .is_some_and(|v| v != &s.overview.snapshot)
        {
            return Err(Error::InvalidRequest);
        }
        data::page(&s, &j.query)
    }
}
