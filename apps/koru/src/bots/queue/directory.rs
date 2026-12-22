// SPDX-License-Identifier: MPL-2.0
//! The workspace directory shares the Inbox query but has its own paging cursor.
use super::*;
use threads::{Page, Tab};

pub(super) struct Directory {
    pub page: Option<Page>,
    // Paint only. A previous revision must never supply a cursor or an open target.
    pub(super) previous: Option<Page>,
    // Refill through the previous cut when the Hub advances, one bounded
    // request at a time. A byte-limited service may stop before row 50.
    wanted: usize,
    pub(super) awaiting_refresh: bool,
}

impl QueueView {
    pub(super) fn progress(&self) -> Option<&Page> {
        if self.attached.is_some() || self.root.is_some() {
            return None;
        }
        self.snapshot
            .as_ref()?
            .progress
            .as_ref()
            .filter(|p| Some(p.stamp) == self.stamp())
    }
    pub(super) fn quiet_inbox(&self) -> bool {
        self.progress().is_some() && (self.filter.is_none() || self.opening_from_list())
    }

    // The Hub already carries active threads for the unfiltered workspace.
    // Keep them visible even if they sort below the first All page.
    pub(super) fn active_threads(&self) -> impl Iterator<Item = &threads::Row> {
        self.progress()
            .filter(|_| self.search.borrow().raw_text().trim().is_empty())
            .into_iter()
            .flat_map(|p| &p.items)
    }

    pub(super) fn reset_search(&mut self) {
        self.search.borrow_mut().set_text(&mut self.engine, "");
        self.inputs = vec![self.search.clone()];
    }

    pub(super) fn search_inbox(&mut self) {
        self.first = 0;
        self.anchor = None;
        self.ended = false;
        self.transition = None;
        self.transition_toast = None;
        self.scroll = 0.;
        self.directory = None;
        self.rebase_directory();
        self.refresh_selection();
    }

    pub(super) fn rebase_directory(&mut self) {
        let Some(first) = self.progress() else {
            self.directory = None;
            return;
        };
        let stamp = first.stamp;
        let d = self.directory.get_or_insert(Directory {
            page: None,
            previous: None,
            wanted: 1,
            awaiting_refresh: false,
        });
        d.awaiting_refresh = false;
        if d.page.as_ref().is_some_and(|page| page.stamp != stamp) {
            d.previous = d.page.take();
        }
        if d.previous.as_ref().is_some_and(|p| {
            p.stamp.membership != stamp.membership || p.stamp.engine_boot != stamp.engine_boot
        }) {
            d.previous = None;
        }
    }

    pub(super) fn directory_job(&self) -> Option<Job> {
        if !self.at_inbox_root()
            || !self.quiet_inbox()
            || self.menu.is_some()
            || self.rows.is_none()
        {
            return None;
        }
        let d = self.directory.as_ref()?;
        if d.awaiting_refresh
            || d.page
                .as_ref()
                .is_some_and(|page| page.next.is_none() || page.items.len() >= d.wanted)
        {
            return None;
        }
        Some(Job::Threads(
            self.scope,
            self.epoch,
            self.stamp()?,
            threads::Threads {
                workspace: self.scope.workspace,
                include_global: self.stamp()?.membership.is_some(),
                tab: Tab::All,
                search: self.search.borrow().value(),
                cursor: d.page.as_ref().and_then(|p| p.next),
            },
        ))
    }

    pub(super) fn directory_received(&mut self, page: Page) -> Result<(), Fault> {
        let stamp = self.stamp().ok_or(Fault::Stale)?;
        let d = self.directory.as_mut().ok_or(Fault::Stale)?;
        append_page(&mut d.page, stamp, page)?;
        d.previous = None;
        let page = d.page.as_ref().unwrap();
        if page.next.is_none() || page.items.len() >= d.wanted {
            d.wanted = page.items.len().max(1);
            if let Some(Action::Conversation(id)) = self.focus
                && self.directory_row(id).is_none()
            {
                self.focus = Some(Action::Input(0));
            }
        }
        self.problem = None;
        Ok(())
    }
}

fn append_page(destination: &mut Option<Page>, stamp: Stamp, page: Page) -> Result<(), Fault> {
    let old = destination.as_ref();
    if page.stamp != stamp
        || old.is_some_and(|p| {
            p.stamp != stamp
                || p.selection != page.selection
                || p.total != page.total
                || p.next.is_none()
        })
        || page.next.is_some_and(|n| {
            n.selection != page.selection
                || n.stamp != stamp
                || page
                    .items
                    .last()
                    .is_none_or(|r| r.thread != n.thread || r.activity_ms != n.activity_ms)
        })
    {
        return Err(Fault::Stale);
    }
    let mut ids: HashSet<_> = old
        .into_iter()
        .flat_map(|p| p.items.iter().map(|r| r.thread))
        .collect();
    if page.items.iter().any(|r| !ids.insert(r.thread)) {
        return Err(Fault::Stale);
    }
    for row in &page.items {
        crate::mainview::thread_unread(row, true);
    }
    if let Some(previous) = destination {
        previous.items.extend(page.items);
        previous.next = page.next;
    } else {
        *destination = Some(page);
    }
    Ok(())
}

// The standalone picker reads through the Inbox worker, but owns its
// selection and cursor. One outstanding request coalesces rapid typing.
pub(crate) struct ChatSearchReader {
    worker: Option<Worker>,
    scope: Scope,
    selection: Option<(Stamp, String)>,
    generation: u64,
    busy: bool,
    previous: Option<Page>,
    pub(crate) page: Option<Page>,
    pub(crate) failed: bool,
}

impl ChatSearchReader {
    pub(crate) fn new(scope: Scope) -> Self {
        Self::with_worker(scope, Worker::start())
    }

    pub(super) fn with_worker(scope: Scope, worker: Option<Worker>) -> Self {
        Self {
            worker,
            scope,
            selection: None,
            generation: 0,
            previous: None,
            busy: false,
            page: None,
            failed: false,
        }
    }

    pub(crate) fn update(&mut self, stamp: Option<Stamp>, query: &str, more: bool) -> bool {
        let selection = stamp.map(|s| (s, query.trim().to_owned()));
        let mut changed = self.selection != selection;
        if changed {
            self.generation = self.generation.wrapping_add(1);
            self.selection = selection;
            self.previous = self
                .page
                .take()
                .or_else(|| self.previous.take())
                .filter(|page| Some(page.stamp) == stamp);
            self.failed = false;
        }
        let Some(worker) = &self.worker else {
            self.failed = !cfg!(test);
            return changed;
        };
        if self.busy {
            match worker.rx.try_recv() {
                Ok(Reply::Threads(scope, generation, sent, answer)) => {
                    self.busy = false;
                    if scope == self.scope && generation == self.generation && Some(sent) == stamp {
                        self.failed = answer
                            .and_then(|page| append_page(&mut self.page, sent, page))
                            .is_err();
                        self.previous = None;
                        return true;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return changed,
                _ => {
                    self.busy = false;
                    self.failed = true;
                    return true;
                }
            }
        }
        if let Some((stamp, search)) = &self.selection
            && !self.failed
            && self
                .page
                .as_ref()
                .is_none_or(|page| more && page.next.is_some())
        {
            let ask = threads::Threads {
                workspace: self.scope.workspace,
                include_global: stamp.membership.is_some(),
                tab: Tab::All,
                search: search.clone(),
                cursor: self.page.as_ref().and_then(|p| p.next),
            };
            self.busy = worker
                .tx
                .try_send(Job::Threads(self.scope, self.generation, *stamp, ask))
                .is_ok();
            self.failed = !self.busy;
            changed |= self.failed;
        }
        changed
    }

    pub(crate) fn visible_page(&self) -> Option<&Page> {
        self.page.as_ref().or(self.previous.as_ref())
    }
    pub(crate) fn reading(&self) -> bool {
        self.busy
    }
}

impl QueueView {
    pub(super) fn more_threads(&mut self) -> bool {
        let Some(d) = &mut self.directory else {
            return false;
        };
        let Some(page) = d.page.as_ref().filter(|p| p.next.is_some()) else {
            return false;
        };
        if self.reading {
            return false;
        }
        d.wanted = page.items.len() + 1;
        self.reset_controls();
        self.deadline = Some(Instant::now());
        true
    }

    pub(crate) fn directory_row(&self, id: Uuid) -> Option<&threads::Row> {
        self.directory
            .as_ref()
            .and_then(|d| d.page.as_ref())
            .filter(|p| Some(p.stamp) == self.stamp())
            .and_then(|p| p.items.iter().find(|r| r.thread == id))
            .or_else(|| self.active_threads().find(|r| r.thread == id))
    }

    pub(super) fn open_directory_row(&mut self, id: Uuid) -> bool {
        let Some(row) = self.directory_row(id) else {
            return false;
        };
        let chat = ChatId::from_uuid(id);
        let target = if row.room {
            Target::Room(chat)
        } else if let Some(bot) = self
            .snapshot
            .as_ref()
            .and_then(|s| s.bots.iter().find(|b| Some(b.id.as_uuid()) == row.bot))
        {
            Target::Thread(bot.clone().into(), chat)
        } else {
            return false;
        };
        self.focus = Some(Action::Conversation(id));
        self.target = Some(target);
        true
    }
}
