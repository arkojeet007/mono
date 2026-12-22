// SPDX-License-Identifier: MPL-2.0
//! A placed Bot's local occurrences are the frozen move source. Overlay only
//! its results, leaving local questions, rooms and unplaced Bots untouched.
//! The actor owns the projection. Only the authenticated IPC thread reads Pods.
use crate::{Database, Error, person::Query, routines::review};
use koru_agent_accounts::cloud_routes::Route;
use koru_ai_core::bots::queue::{Address, CardId, Level, Order, RoutineCount, RoutineShare};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(crate) type Inbox = BTreeMap<Uuid, Placed>;

pub(crate) struct Placed {
    pub route: Route,
    version: u64,
    pub results: Results,
    // Allow a window still looking at a just-settled card to ask whether
    // it is gone. Never acknowledge arbitrary, possibly foreign IDs.
    pub gone: BTreeSet<Uuid>,
    // A pass filtered to a Pod-only Routine must still be able to read
    // its empty last page after the next poll drops that Routine's share.
    pub known_routines: BTreeSet<Uuid>,
    // A cleared routine can still appear in All threads. Keep the latest
    // title for this placement without writing into the frozen move source.
    pub titles: BTreeMap<Uuid, (u32, String)>,
}

impl Placed {
    pub fn new(route: Route) -> Self {
        Self {
            route,
            version: 0,
            results: Results::default(),
            gone: Default::default(),
            known_routines: Default::default(),
            titles: Default::default(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Results {
    pub items: BTreeMap<Uuid, review::Item>,
    pub routines: BTreeMap<Uuid, Metadata>,
}

#[derive(PartialEq)]
pub(crate) struct Metadata {
    thread: Uuid,
    importance: Level,
    share: RoutineShare,
    deleted: bool,
}

impl Metadata {
    pub fn count(&self, bot: Uuid, results: u64, questions: u64) -> RoutineCount {
        RoutineCount {
            bot,
            share: RoutineShare {
                results,
                questions,
                ..self.share.clone()
            },
            deleted: self.deleted,
            // The Reviews protocol does not carry main-chat sequences.
            through_sequence: None,
        }
    }

    pub fn address(&self, bot: Uuid, item: &review::Item) -> Address {
        Address {
            order: Order {
                level: self.importance,
                to_read: true,
                at_ms: item.published_at_ms,
                id: CardId::Result(item.occurrence),
            },
            bot: Some(bot),
            thread: self.thread,
            room: false,
            routine: Some(item.routine),
            result_sequence: None,
        }
    }
}

/// Only install a complete set. A cursor going backwards in the newest-first
/// feed, a changed total or a repeated occurrence must not drop other cards.
pub(crate) fn collect(
    bot: Uuid,
    mut page: review::Page,
    mut read: impl FnMut(Query) -> Result<serde_json::Value, Error>,
) -> Result<Results, Error> {
    let mut results = Results::default();
    let count = page.count;
    let shares = std::mem::take(&mut page.routines);
    let mut seen = BTreeSet::new();
    let mut before = None;
    loop {
        if page.bot != bot || page.count != count {
            return Err(Error::InvalidRequest);
        }
        for item in page.items {
            if item.occurrence.is_nil() || !seen.insert(item.occurrence) {
                return Err(Error::InvalidRequest);
            }
            if item.review.as_deref() == Some("pending") {
                if item.routine.is_nil()
                    || item.question.is_some()
                    || item.failed_start.is_some()
                    || item.room_hop_pause.is_some()
                {
                    return Err(Error::InvalidRequest);
                }
                results.items.insert(item.occurrence, item);
            }
        }
        let Some(next) = page.next else { break };
        let key = (next.at_ms, next.id);
        if before.is_some_and(|last| key >= last)
            || seen.len() as u64 >= count
            || !results.items.contains_key(&next.id)
        {
            return Err(Error::InvalidRequest);
        }
        before = Some(key);
        page = serde_json::from_value(read(Query::RoutineReviews {
            bot,
            before: Some(next),
            routine: None,
            thread: None,
        })?)
        .map_err(|_| Error::InvalidRequest)?;
    }
    if seen.len() as u64 != count {
        return Err(Error::InvalidRequest);
    }
    for item in results.items.values() {
        let routine = item.routine;
        if results.routines.contains_key(&routine) {
            continue;
        }
        let share = shares
            .iter()
            .find(|s| s.routine == routine)
            .ok_or(Error::InvalidRequest)?;
        let meta = match read(Query::Routine {
            bot,
            routine,
            before: None,
            limit: 1,
        }) {
            Ok(value) => {
                #[derive(serde::Deserialize)]
                struct Detail {
                    routine: Header,
                }
                #[derive(serde::Deserialize)]
                struct Header {
                    id: Uuid,
                    bot: Uuid,
                    thread: Uuid,
                    #[serde(default)]
                    importance: Level,
                }
                let header = serde_json::from_value::<Detail>(value)
                    .map_err(|_| Error::InvalidRequest)?
                    .routine;
                if header.id != routine || header.bot != bot || header.thread.is_nil() {
                    return Err(Error::InvalidRequest);
                }
                Metadata {
                    thread: header.thread,
                    importance: header.importance,
                    share: share.clone(),
                    deleted: false,
                }
            }
            // Deleted Routines retain their results but no longer allow a
            // definition read. Their cards can still be read by occurrence.
            Err(Error::NotAllowed) => Metadata {
                thread: Uuid::nil(),
                importance: Level::Normal,
                share: share.clone(),
                deleted: true,
            },
            Err(e) => return Err(e),
        };
        results.routines.insert(routine, meta);
    }
    Ok(results)
}

pub(crate) enum Update {
    Refresh(Results),
    Settled(Uuid),
    Importance {
        routine: Uuid,
        thread: Uuid,
        level: Level,
    },
    Edited {
        routine: Uuid,
        thread: Uuid,
        revision: u32,
        name: String,
        next_due_ms: Option<i64>,
    },
}

impl Database {
    pub(crate) fn apply_reviews(&mut self, route: Route, version: u64, update: Update) {
        let new_placement = !self.cloud_inbox.contains_key(&route.bot);
        let placed = self
            .cloud_inbox
            .entry(route.bot)
            .or_insert_with(|| Placed::new(route));
        if placed.route != route {
            return;
        }
        match update {
            Update::Importance {
                routine,
                thread,
                level,
            } => {
                if version <= placed.version {
                    return;
                }
                let Some(meta) = placed.results.routines.get_mut(&routine) else {
                    return;
                };
                if meta.thread != thread || meta.deleted {
                    return;
                }
                placed.version = version;
                if meta.importance == level {
                    return;
                }
                meta.importance = level;
                self.invalidate_inbox();
                return;
            }
            Update::Refresh(mut results) => {
                if version <= placed.version {
                    return;
                }
                placed.version = version;
                for meta in results.routines.values_mut().filter(|r| !r.deleted) {
                    let share = &mut meta.share;
                    if let Some((revision, name)) = placed.titles.get(&meta.thread)
                        && *revision > share.revision
                    {
                        share.revision = *revision;
                        share.name.clone_from(name);
                    } else {
                        placed
                            .titles
                            .insert(meta.thread, (share.revision, share.name.clone()));
                    }
                }
                if !new_placement
                    && placed.results.routines == results.routines
                    && placed.results.items.keys().eq(results.items.keys())
                {
                    return;
                }
                placed.gone.extend(
                    placed
                        .results
                        .items
                        .keys()
                        .filter(|id| !results.items.contains_key(id))
                        .copied(),
                );
                placed
                    .known_routines
                    .extend(results.routines.keys().copied());
                placed.results = results;
            }
            Update::Edited {
                routine,
                thread,
                revision,
                name,
                next_due_ms,
            } => {
                if placed
                    .titles
                    .get(&thread)
                    .is_some_and(|(current, _)| *current >= revision)
                {
                    return;
                }
                if let Some(meta) = placed.results.routines.get_mut(&routine) {
                    if meta.thread != thread || meta.deleted || meta.share.revision > revision {
                        return;
                    }
                    meta.share.name.clone_from(&name);
                    meta.share.revision = revision;
                    meta.share.next_due_ms = next_due_ms;
                }
                placed.titles.insert(thread, (revision, name));
                placed.version = placed.version.max(version);
            }
            Update::Settled(id) => {
                placed.version = placed.version.max(version);
                placed.gone.insert(id);
                if placed.results.items.remove(&id).is_none() && !new_placement {
                    return;
                }
                self.invalidate_inbox();
                return;
            }
        }
        for item in placed.results.items.values_mut() {
            let share = &placed.results.routines[&item.routine].share;
            item.name.clone_from(&share.name);
            item.revision = share.revision;
        }
        self.invalidate_inbox();
    }
}
