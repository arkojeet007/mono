// SPDX-License-Identifier: MPL-2.0
//! In progress and All are workspace selections. They do not borrow the
//! card cursor, the Bot filter or an open draft.
use super::*;
use threads::{Page, Tab};

pub(super) struct Directory {
    pub tab: Tab,
    pub page: Option<Page>,
    // Refill through the previous cut when the Hub advances, one bounded
    // request at a time. A byte-limited service may stop before row 50.
    wanted: usize,
    search: String,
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
    pub(super) fn change_tab(&mut self, tab: Option<Tab>) -> bool {
        if self.progress().is_none()
            || self.menu.is_some()
            || self.current.is_some()
            || self.seek.is_some()
            || self.pending.is_some()
            || self.history.is_some()
        {
            return false;
        }
        if self.directory.as_ref().map(|d| d.tab) == tab {
            return true;
        }
        self.directory = tab.map(|tab| Directory {
            tab,
            search: String::new(),
            page: None,
            wanted: 1,
        });
        self.inputs.clear();
        if self.directory.is_some() {
            self.inputs.push(Rc::new(RefCell::new(TextInput::with_text(
                &mut self.engine,
                koru_draw::theme::role::ui(),
                "",
            ))));
        }
        self.filter = None;
        self.first = 0;
        self.size = 200;
        self.more = false;
        self.entrance = None;
        self.anchor = None;
        self.seen.clear();
        self.notice = None;
        self.transition = None;
        self.ended = false;
        self.rows = None;
        self.chips.clear();
        self.scroll = 0.;
        self.focus = Some(Action::Tab(tab));
        self.opening += 1;
        self.rebase_directory();
        self.invalidate_read();
        self.deadline = Some(Instant::now());
        true
    }

    pub(super) fn search_directory(&mut self) {
        let Some(d) = self.directory.as_mut() else {
            return;
        };
        let text = self.inputs[0].borrow().value();
        if text == d.search {
            return;
        }
        d.search = text;
        d.wanted = 1;
        self.scroll = 0.;
        self.rebase_directory();
        self.invalidate_read();
        self.deadline = Some(Instant::now());
    }

    pub(super) fn rebase_directory(&mut self) {
        let Some(d) = self.directory.as_ref() else {
            return;
        };
        let Some(first) = self.progress() else {
            self.directory = None;
            self.inputs.clear();
            self.focus = None;
            self.scroll = 0.;
            self.opening += 1;
            return;
        };
        let initial =
            (d.tab == Tab::InProgress && d.search.trim().is_empty()).then(|| first.clone());
        let d = self.directory.as_mut().unwrap();
        d.page = initial;
        if let Some(page) = &d.page {
            for row in &page.items {
                crate::mainview::thread_unread(row, true);
            }
        }
    }

    pub(super) fn directory_job(&mut self) -> Option<Job> {
        let d = self.directory.as_ref()?;
        if d.page
            .as_ref()
            .is_some_and(|page| page.next.is_none() || page.items.len() >= d.wanted)
        {
            self.dirty = false;
            return None;
        }
        Some(Job::Threads(
            self.scope,
            self.epoch,
            self.stamp()?,
            threads::Threads {
                workspace: self.scope.workspace,
                include_global: self.stamp()?.membership.is_some(),
                tab: d.tab,
                search: d.search.clone(),
                cursor: d.page.as_ref().and_then(|p| p.next),
            },
        ))
    }

    pub(super) fn directory_received(&mut self, page: Page) -> Result<(), Fault> {
        let stamp = self.stamp().ok_or(Fault::Stale)?;
        let d = self.directory.as_mut().ok_or(Fault::Stale)?;
        let old = d.page.as_ref();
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
        if page.items.iter().any(|r| {
            !ids.insert(r.thread)
                || (d.tab == Tab::InProgress && r.state != threads::State::Working)
        }) {
            return Err(Fault::Stale);
        }
        for row in &page.items {
            crate::mainview::thread_unread(row, true);
        }
        if let Some(previous) = &mut d.page {
            previous.items.extend(page.items);
            previous.next = page.next;
        } else {
            d.page = Some(page);
        }
        let page = d.page.as_ref().unwrap();
        self.dirty = page.next.is_some() && page.items.len() < d.wanted;
        if !self.dirty {
            d.wanted = page.items.len().max(1);
            if let Some(Action::Conversation(id)) = self.focus
                && !page.items.iter().any(|r| r.thread == id)
            {
                self.focus = Some(Action::Input(0));
            }
        }
        self.problem = None;
        Ok(())
    }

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
        self.invalidate_read();
        self.deadline = Some(Instant::now());
        true
    }

    pub(crate) fn directory_row(&self, id: Uuid) -> Option<&threads::Row> {
        self.directory
            .as_ref()?
            .page
            .as_ref()
            .filter(|p| Some(p.stamp) == self.stamp())
            .and_then(|p| p.items.iter().find(|r| r.thread == id))
    }

    pub(super) fn open_directory_row(&mut self, id: Uuid) -> bool {
        let Some(row) = self.directory_row(id) else {
            return false;
        };
        let chat = ChatId::from_uuid(id);
        self.target = Some(if row.room {
            Target::Room(chat)
        } else if let Some(bot) = self
            .snapshot
            .as_ref()
            .and_then(|s| s.bots.iter().find(|b| Some(b.id.as_uuid()) == row.bot))
        {
            Target::Thread(bot.clone().into(), chat)
        } else {
            return false;
        });
        true
    }
}
