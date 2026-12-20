// SPDX-License-Identifier: MPL-2.0

//! What the person opens, told to this device's Recent — and what they cleared
//! from it, heard back.
//!
//! **An open is a tab that came to show something it did not.** Every way of
//! opening something ends in a tab, so the tabs are compared with what they
//! showed last turn instead of every door having to say so. Going to a tab
//! that is open is not an open. A tab that *arrived* — a restored session, a
//! workspace's own tabs, one dragged in from another window — was opened
//! before, and what it shows first is taken as known
//! ([`MainView::tabs_arrived`]).
//!
//! The client arrives during drawing, as [`WelcomeProgress`]'s does, and no
//! request is made on the event thread. A window with no client — every unit
//! test — makes none at all.
//!
//! [`WelcomeProgress`]: super::welcome_progress::WelcomeProgress

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use koru_ai_core::bots::BotId;
use koru_api_client::{Client, FederatedSearchRequest, RecentKind, RecordRecent, SearchQuery};
use koru_core::{DocumentId, NodeId, ProfileId, WorkspaceId};
use koru_session_protocol::{ProfileKind, SessionId};
use koru_settings_ui::{AccountPage, FoundPage};

use super::MainView;
use super::tab::{Tab, TabView};
use crate::panes::explore::rail::RailTarget;

/// How soon to look again for an answer that is owed.
const POLL: Duration = Duration::from_millis(50);
/// How long a failed read waits before it is tried again.
const RETRY: Duration = Duration::from_secs(30);
/// Opens held while there is nobody to tell yet. The list itself keeps fewer.
const HELD: usize = 32;

/// The last clear each profile had in this process, for its other windows.
static CLEARED: Mutex<Vec<(ProfileId, i64)>> = Mutex::new(Vec::new());

/// Recent was cleared for `profile` from outside this process. Its windows
/// hear of it on their next turn.
pub(crate) fn recents_cleared_elsewhere(profile: ProfileId, at: i64) {
    let mut cleared = CLEARED.lock().unwrap_or_else(|held| held.into_inner());
    cleared.retain(|(whose, _)| *whose != profile);
    cleared.push((profile, at));
}

/// What a tab shows, as far as Recent is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// Nothing Recent lists: a queue, Welcome, a file, an unsent chat.
    Nothing,
    /// Something, once its owner has said what.
    Later,
    Document(DocumentId, Option<WorkspaceId>),
    Canvas(DocumentId, Option<WorkspaceId>),
    List(koru_core::ids::ListId),
    Chat(koru_ai_ui::ChatId),
    Bot(BotId, Option<WorkspaceId>),
    Session(SessionId),
    /// One tab whatever page it is on: the page it opened on is the one
    /// recorded, and reading through the others opens nothing.
    Settings,
}

#[derive(Clone, Copy, Debug)]
enum Known {
    /// Opened before it came here; what it shows first is no news.
    Arrived,
    Showing(Shown),
}

#[derive(Default)]
pub(super) struct Opened {
    client: Option<Client>,
    tabs: HashMap<u64, Known>,
    /// Opens not sent yet: no profile to say them of, or no client.
    held: Vec<RecordRecent>,
    worker: Option<Sender<(Client, RecordRecent)>>,
    /// The last clear this window acted on, as its settings keep it.
    pub(super) cleared_at: i64,
    /// Every clear acted on. A page can go on saying an older one, and that
    /// is not another clear.
    heard: Vec<i64>,
    /// The profile whose clears have been asked about.
    asked: Option<ProfileId>,
    answer: Option<(ProfileId, Receiver<Result<Option<i64>, String>>)>,
    retry_at: Option<Instant>,
    #[cfg(test)]
    pub(super) recorded: Vec<RecordRecent>,
}

impl Opened {
    /// Cache the store client supplied during drawing. **No request is made
    /// here.**
    pub(super) fn set_client(&mut self, client: Option<Client>) {
        self.client = client;
    }

    /// The last clear this window's settings knew of.
    pub(super) fn restore_cleared(&mut self, at: i64) {
        self.cleared_at = at;
        self.heard = vec![at];
        self.asked = None;
    }

    fn record(&mut self, opened: RecordRecent) {
        #[cfg(test)]
        self.recorded.push(opened.clone());
        self.held.push(opened);
        if self.held.len() > HELD {
            self.held.remove(0);
        }
        self.send_held();
    }

    /// One worker, so that what was opened last is written last.
    fn send_held(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        for opened in std::mem::take(&mut self.held) {
            let worker = match &self.worker {
                Some(worker) => worker,
                None => match start_worker() {
                    Some(worker) => self.worker.insert(worker),
                    None => return,
                },
            };
            if worker.send((client.clone(), opened)).is_err() {
                self.worker = None;
            }
        }
    }

    /// Only while an answer is owed, or a question is due.
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.client.as_ref()?;
        if self.answer.is_some() {
            return Some(Instant::now() + POLL);
        }
        self.retry_at
    }

    /// Ask once for each profile when its Recent was last cleared, which may
    /// have been while this window was closed. Answers it when it lands.
    fn ask_cleared(&mut self, profile: ProfileId, now: Instant) -> Option<(ProfileId, i64)> {
        let mut heard = None;
        if let Some((whose, answer)) = &self.answer {
            match answer.try_recv() {
                Ok(Ok(at)) => {
                    heard = at.map(|at| (*whose, at));
                    self.answer = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.answer = None;
                    self.asked = None;
                    self.retry_at = Some(now + RETRY);
                }
            }
        }
        let due = self.answer.is_none()
            && self.asked != Some(profile)
            && self.retry_at.is_none_or(|at| at <= now);
        if let Some(client) = self.client.clone()
            && due
        {
            self.retry_at = None;
            self.asked = Some(profile);
            let (tx, rx) = mpsc::channel();
            let started = std::thread::Builder::new()
                .name("koru-recents-cleared".into())
                .spawn(move || {
                    let asked = client.search(&FederatedSearchRequest {
                        query: SearchQuery {
                            page_size: 1,
                            ..SearchQuery::default()
                        },
                        include_ai: false,
                        profile: Some(koru_ai_core::ProfileId::from_uuid(profile.as_uuid())),
                        include_recents: true,
                        ..FederatedSearchRequest::default()
                    });
                    let _ = tx.send(
                        asked
                            .map(|answer| answer.recents_cleared_at_ms)
                            .map_err(|error| error.to_string()),
                    );
                });
            match started {
                Ok(_) => self.answer = Some((profile, rx)),
                Err(_) => {
                    self.asked = None;
                    self.retry_at = Some(now + RETRY);
                }
            }
        }
        heard
    }
}

/// Fire and forget: an open that could not be written is one row of a list
/// the next open writes again.
fn start_worker() -> Option<Sender<(Client, RecordRecent)>> {
    let (tx, rx) = mpsc::channel::<(Client, RecordRecent)>();
    std::thread::Builder::new()
        .name("koru-recents".into())
        .spawn(move || {
            while let Ok((client, opened)) = rx.recv() {
                if let Err(error) = client.record_recent(&opened) {
                    eprintln!("[Koru][recents] an open was not recorded: {error}");
                }
            }
        })
        .ok()
        .map(|_| tx)
}

impl MainView {
    /// Tabs came here that were opened before: a restored session, another
    /// workspace's own, one from another window.
    pub(super) fn tabs_arrived(&mut self) {
        let ids: Vec<u64> = self.every_tab().map(|tab| tab.id).collect();
        for id in ids {
            self.opened.tabs.entry(id).or_insert(Known::Arrived);
        }
    }

    fn every_tab(&self) -> impl Iterator<Item = &Tab> {
        self.panes
            .iter_groups()
            .flat_map(|(_, group)| group.iter_tabs())
    }

    /// Record what was opened since the last turn, and act on a clear.
    pub(super) fn maintain_opened(&mut self, now: Instant) -> bool {
        self.opened.send_held();
        if self.launcher_profile().is_none() || self.search_only {
            return false;
        }
        let shown: Vec<(u64, Shown)> = self
            .every_tab()
            .map(|tab| (tab.id, self.shown_in(tab)))
            .collect();
        self.opened
            .tabs
            .retain(|id, _| shown.iter().any(|(open, _)| open == id));
        for (id, shown) in shown {
            let news = match (self.opened.tabs.get(&id), shown) {
                // Not known yet, so nothing is settled about the tab either:
                // what it turns out to be is an open if the tab is new.
                (_, Shown::Later) => continue,
                (Some(Known::Arrived), _) => false,
                (Some(Known::Showing(before)), now) => *before != now,
                (None, _) => true,
            };
            if news {
                self.record_tab(id);
            }
            self.opened.tabs.insert(id, Known::Showing(shown));
        }
        self.notice_clears(now)
    }

    fn shown_in(&self, tab: &Tab) -> Shown {
        let home = tab.home_workspace().or_else(|| self.current_workspace());
        match &tab.view {
            TabView::Leaf(_) if tab.draft.is_none() && tab.whats_new.is_none() => tab
                .document
                .map_or(Shown::Nothing, |id| Shown::Document(id, home)),
            TabView::Canvas(_) => tab
                .document
                .map_or(Shown::Nothing, |id| Shown::Canvas(id, home)),
            TabView::Tasks(view) => match view.target() {
                RailTarget::List(list) => Shown::List(list),
                RailTarget::Bucket(_) | RailTarget::Reminders => Shown::Nothing,
            },
            TabView::AiChat(view) => view.chat_id().map_or(Shown::Nothing, Shown::Chat),
            TabView::Bot(view) => view
                .known_bot()
                .map_or(Shown::Later, |bot| Shown::Bot(bot, home)),
            TabView::Session(view) => match view.session.and_then(|id| self.summary_of(id)) {
                None => Shown::Later,
                Some(session) => match terminal_kind(session) {
                    Some(_) => Shown::Session(session.id),
                    None => Shown::Nothing,
                },
            },
            TabView::Settings(_) => Shown::Settings,
            _ => Shown::Nothing,
        }
    }

    fn summary_of(&self, id: SessionId) -> Option<&koru_session_protocol::SessionSummary> {
        self.explore
            .agent_sessions()
            .iter()
            .find(|session| session.id == id)
    }

    /// The person opened what this tab shows.
    pub(super) fn record_tab(&mut self, id: u64) {
        let Some((shown, page)) = self.every_tab().find(|tab| tab.id == id).map(|tab| {
            let page = match &tab.view {
                TabView::Settings(view) => Some(view.found_page()),
                _ => None,
            };
            (self.shown_in(tab), page)
        }) else {
            return;
        };
        match shown {
            Shown::Nothing | Shown::Later => {}
            Shown::Document(id, home) => {
                self.record(RecentKind::Document, home, id.as_uuid().to_string(), None)
            }
            Shown::Canvas(id, home) => {
                self.record(RecentKind::Canvas, home, id.as_uuid().to_string(), None)
            }
            Shown::List(list) => self.record(
                RecentKind::TaskList,
                self.current_workspace(),
                list.to_storage(),
                None,
            ),
            Shown::Chat(chat) => self.record(RecentKind::Chat, None, chat.to_string(), None),
            Shown::Bot(bot, home) => {
                self.record(RecentKind::Bot, home, bot.as_uuid().to_string(), None)
            }
            Shown::Session(id) => {
                let opened = self.summary_of(id).and_then(|session| {
                    Some((
                        terminal_kind(session)?,
                        crate::terminal_prefs::agent_key(&session.profile),
                        session.working_directory.clone(),
                    ))
                });
                if let Some((kind, key, folder)) = opened {
                    if kind == RecentKind::AgentTerminal {
                        self.launched.last_agent = Some(key.clone());
                    }
                    self.record(kind, None, key, folder);
                }
            }
            Shown::Settings => {
                if let Some(page) = page {
                    self.record(RecentKind::Settings, None, page.token().to_owned(), None);
                }
            }
        }
    }

    /// A page of Settings was asked for by name, in a tab that may have been
    /// open on another.
    pub(super) fn record_settings_page(&mut self, page: FoundPage) {
        self.record(RecentKind::Settings, None, page.token().to_owned(), None);
        self.pass_over_tab();
    }

    /// A task was opened, on the page it is on now. The page was the way to
    /// it, and is not a second thing opened.
    pub(super) fn record_task(&mut self, document: DocumentId, node: NodeId) {
        self.record(
            RecentKind::Task,
            self.current_workspace(),
            document.as_uuid().to_string(),
            Some(node.to_storage()),
        );
        self.pass_over_tab();
    }

    fn pass_over_tab(&mut self) {
        let tab = self.tabs().active_tab();
        let (id, shown) = (tab.id, self.shown_in(tab));
        self.opened.tabs.insert(id, Known::Showing(shown));
    }

    fn record(
        &mut self,
        kind: RecentKind,
        workspace: Option<WorkspaceId>,
        target_id: String,
        sub_id: Option<String>,
    ) {
        let Some(profile) = self.launcher_profile() else {
            return;
        };
        self.opened.record(RecordRecent {
            kind,
            profile_id: koru_ai_core::ProfileId::from_uuid(profile.as_uuid()),
            workspace_id: workspace
                .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid())),
            target_id,
            sub_id,
        });
    }

    // ------------------------------------------------------------- clearing

    /// Recent is cleared for a whole profile, from any window or while this
    /// one was closed. What this window keeps of it goes too, once for each
    /// clear.
    fn notice_clears(&mut self, now: Instant) -> bool {
        let Some(profile) = self.launcher_profile() else {
            return false;
        };
        let mut said: Vec<(ProfileId, i64)> = self
            .every_tab()
            .filter_map(|tab| match &tab.view {
                TabView::NewTab(page) => page.surface()?.recents_cleared(),
                _ => None,
            })
            .chain(
                [&self.search, &self.retained_search]
                    .into_iter()
                    .filter_map(|panel| panel.as_ref().and_then(|panel| panel.recents_cleared())),
            )
            .collect();
        said.extend(self.opened.ask_cleared(profile, now));
        said.extend(
            CLEARED
                .lock()
                .unwrap_or_else(|held| held.into_inner())
                .iter()
                .copied(),
        );
        let mut changed = false;
        for (whose, at) in said {
            if whose == profile && !self.opened.heard.contains(&at) {
                changed |= self.recents_were_cleared(profile, at);
            }
        }
        changed
    }

    /// Recent was cleared for `profile`, the one this window is on, and `at`
    /// is that clear's token: compared, never ordered.
    pub(super) fn recents_were_cleared(&mut self, profile: ProfileId, at: i64) -> bool {
        self.opened.heard.push(at);
        recents_cleared_elsewhere(profile, at);
        if at == self.opened.cleared_at {
            return false;
        }
        self.opened.cleared_at = at;
        self.clear_recents();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.iter_tabs_mut() {
                if let TabView::NewTab(page) = &mut tab.view
                    && let Some(surface) = page.surface_mut()
                {
                    surface.revisit();
                }
            }
        }
        true
    }
}

fn terminal_kind(session: &koru_session_protocol::SessionSummary) -> Option<RecentKind> {
    if session.origin.chat().is_some() {
        return None;
    }
    match super::launcher::session_kind(session) {
        ProfileKind::Shell => Some(RecentKind::Shell),
        ProfileKind::Agent => Some(RecentKind::AgentTerminal),
        // A profile of the person's own is not in the catalogue a recent one
        // is started again from.
        ProfileKind::Custom => None,
    }
}

impl crate::settings_view::SettingsView {
    /// The page it is on, as search and Recent name it.
    pub(super) fn found_page(&self) -> FoundPage {
        use crate::manage::Page;
        match self.manage_page() {
            None => FoundPage::Page(self.page()),
            Some(page) => FoundPage::Account(match page {
                Page::Cloud => AccountPage::Cloud,
                Page::Devices => AccountPage::Devices,
                Page::Workspaces(_) => AccountPage::Workspaces,
                Page::Profile(_) | Page::NewProfile => AccountPage::Profiles,
            }),
        }
    }
}
