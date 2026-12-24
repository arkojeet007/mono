// SPDX-License-Identifier: MPL-2.0

//! What each choice in the Launcher opens, starts or makes.

use koru_ai_ui::Brought;
use koru_search_ui::{Pasted, PastedUse};

use super::*;
use koru_agent_wire::Attached;

impl MainView {
    /// Act on what was chosen on the New Tab in front, or on the panel.
    pub(in crate::mainview) fn service_launchers(&mut self) {
        loop {
            let chosen = match &mut self.tabs_mut().active_mut().view {
                TabView::NewTab(page) => page.surface_mut().and_then(|page| page.take_chosen()),
                _ => None,
            };
            let Some((choice, disposition)) = chosen else {
                break;
            };
            self.choose(choice, disposition);
        }
        self.service_search_outputs();
    }

    fn service_search_outputs(&mut self) {
        while let Some((choice, disposition)) =
            self.search.as_mut().and_then(|search| search.take_chosen())
        {
            self.choose(choice, disposition);
        }
        let Some(request) = self.search.as_mut().and_then(View::take_window_request) else {
            return;
        };
        if self.search_only {
            self.window_request = Some(request);
        } else {
            self.search = None;
        }
    }

    /// Open, start or make what was chosen, where it was asked for.
    pub(in crate::mainview) fn choose(&mut self, choice: Choice, disposition: Disposition) -> bool {
        // The Launcher stays, and waits for the Store.
        let chatted = match choice {
            Choice::Pasted {
                ref pasted,
                into: PastedUse::Chat,
                ..
            } => Some(pasted.clone()),
            Choice::Pasted { pasted, into, note } => {
                return self.keep_pasted(pasted, into, note, disposition);
            }
            Choice::StopSaving => {
                self.stop_keeping();
                return true;
            }
            _ => None,
        };
        // A result opens in the window that has it, and the shell opens the
        // other windows: both are the shell's to route.
        let routed = matches!(&choice, Choice::Ask(PaneRequest::Navigate { .. }));
        let panel = self.search.is_some() && !self.search_only;
        if !routed {
            // Everything else happens now, so the panel has nothing to wait
            // for. A routed result closes it when it lands.
            self.put_search_away();
        }
        let seat = Seat::on(choice);
        let done = match disposition {
            Disposition::NewWindow
                if !routed && !self.search_only && seat.choice.has_a_window() =>
            {
                self.launched.windows.push(Some(seat));
                true
            }
            Disposition::Split if !self.search_only && seat.choice.has_a_place() => self
                .open_beside(Seat {
                    beside: true,
                    ..seat
                }),
            _ => self.open_here(seat),
        };
        // Nothing opened, so the panel is still where the person is.
        if !done && panel && self.search.is_none() {
            self.search = self.retained_search.take();
        }
        if done && let Some(pasted) = chatted {
            self.release_pasted(&pasted);
        }
        done
    }

    /// Keep the panel for next time, closed.
    pub(super) fn put_search_away(&mut self) {
        if !self.search_only
            && let Some(search) = self.search.take()
        {
            self.retained_search = Some(search);
        }
    }

    /// The New Tab in front, whose place whatever opens next takes.
    pub(in crate::mainview) fn new_tab_in_front(&self) -> Option<u64> {
        let tab = self.tabs().active_tab();
        (matches!(tab.view, TabView::NewTab(_)) && !self.search_only).then_some(tab.id)
    }

    pub(super) fn open_here(&mut self, seat: Seat) -> bool {
        let left = self.new_tab_in_front();
        let done = self.perform(seat);
        self.retire_new_tab(left);
        done
    }

    fn open_beside(&mut self, seat: Seat) -> bool {
        // A document has its own split: the copy beside is wanted even when
        // the document is already a tab here.
        if let Choice::Ask(PaneRequest::Navigate {
            target: koru_workspace_host::NavigationTarget::Document { document, .. },
            ..
        }) = &seat.choice
        {
            self.pending_lands
                .push_back((*document, koru_editor::OpenWhere::Split(SplitSide::Right)));
            return self.perform(seat);
        }
        self.record_jump();
        self.split_with(Tab::new_tab(), SplitSide::Right);
        let place = self.new_tab_in_front();
        let done = self.perform(seat);
        if !done && let Some(place) = place {
            self.close_new_tab(place);
        }
        self.retire_new_tab(place);
        done
    }

    /// `left` was in front when something was opened from it. It is closed
    /// when that led to another tab; one still in front is kept, because
    /// nothing has opened yet.
    pub(in crate::mainview) fn retire_new_tab(&mut self, left: Option<u64>) {
        if let Some(left) = left
            && self.tabs().active_tab().id != left
        {
            self.close_new_tab(left);
        }
    }

    fn close_new_tab(&mut self, id: u64) {
        let found = self.panes.iter_groups().find_map(|(path, group)| {
            group
                .iter_tabs()
                .any(|tab| tab.id == id && matches!(tab.view, TabView::NewTab(_)))
                .then_some(path)
        });
        let tabs: usize = self
            .panes
            .iter_groups()
            .map(|(_, group)| group.iter_tabs().count())
            .sum();
        if let Some(path) = found
            && tabs > 1
        {
            self.take_tab_from_group(&path, id);
            self.settle_pane_drop(None);
        }
    }

    fn perform(&mut self, seat: Seat) -> bool {
        let Seat {
            choice,
            beside,
            arrival,
            ..
        } = seat;
        let in_a_chat = matches!(
            choice,
            Choice::New {
                item: NewItem::Chat,
                ..
            } | Choice::Create(Create::Ask { .. })
                | Choice::Pasted { .. }
                | Choice::ChatWith { .. }
        );
        let done = self.carry_out(choice, beside);
        // Going to what is already in front changes nothing and is done all
        // the same. Only a chat that did not open leaves words behind.
        if (done || !in_a_chat)
            && let Some(arrival) = arrival
        {
            self.landed(arrival, in_a_chat);
        }
        done
    }

    fn carry_out(&mut self, choice: Choice, beside: bool) -> bool {
        match choice {
            Choice::Ask(PaneRequest::Navigate {
                target,
                match_text,
                disposition,
            }) => {
                if let koru_workspace_host::NavigationTarget::Document { document, .. } = &target {
                    self.record_reopened(*document);
                }
                // A same-window target records *here*: the landing that
                // follows must not, or a workspace switch would put the
                // destination's default document into Back.
                if !matches!(disposition, SearchTargetDisposition::NewWindow) {
                    self.record_jump();
                }
                // Beside what is open *here*: a copy in another window is not
                // the answer to that.
                let disposition = if beside {
                    SearchTargetDisposition::SourceWindow
                } else {
                    disposition
                };
                self.ask_pane(PaneRequest::Navigate {
                    target,
                    match_text,
                    disposition,
                })
            }
            Choice::Ask(PaneRequest::OpenChatLink { chat, block }) if beside => {
                View::open_chat_tab(self, &chat, block.as_deref())
            }
            Choice::Ask(request) => self.ask_pane(request),
            Choice::Bot { bot, workspace } => self.open_chosen_bot(bot, workspace),
            Choice::Project(project) => {
                self.reveal_in_column(crate::mainview::layout::ColumnPlace::CodeItem {
                    project,
                    worktree_path: None,
                    session: None,
                });
                // No tab is on it, so only a chosen row keeps it marked.
                self.explore
                    .select_only(koru_core::NodeId::from_uuid(project.as_uuid()));
                true
            }
            Choice::Settings(page) => self.open_found_page(&page),
            Choice::Session(session) => self.open_session_tab_for_existing(session),
            Choice::Terminal { key, folder } => self.reopen_terminal(&key, folder),
            Choice::New { item, words } => self.start_new(item, words),
            Choice::Create(create) => self.create_from_words(create, beside),
            Choice::Pasted { pasted, note, .. } => self.open_chat_about(&pasted, &note),
            Choice::ChatWith {
                words,
                send,
                attached,
            } => {
                self.dismiss_bots_empty();
                let brought = match attached {
                    Attached {
                        picture: Some(picture),
                        ..
                    } => Some(Brought::PictureFile(picture)),
                    Attached {
                        text: Some(text), ..
                    } => Some(Brought::Text(text)),
                    Attached { files, .. } if files.is_empty() => None,
                    Attached { files, .. } => Some(Brought::Files(files)),
                };
                self.open_chat_with(words.as_deref(), send, brought)
            }
            // Done before anything is opened: see `choose`.
            Choice::StopSaving => false,
            Choice::Command(command) => self.run_command(command),
            Choice::OpenTabs => self.cycle_tab(1),
            Choice::LibraryHome => self.open_library_home(),
        }
    }

    fn open_chosen_bot(&mut self, bot: uuid::Uuid, workspace: Option<WorkspaceId>) -> bool {
        if let Some(workspace) = workspace
            && self.current_workspace() != Some(workspace)
            && let Some(profile) = self.launcher_profile()
        {
            self.take_seat(Seat {
                workspace: Some(workspace),
                ..Seat::on(Choice::Bot {
                    bot,
                    workspace: Some(workspace),
                })
            });
            return self.ask_pane(PaneRequest::SwitchToWorkspaceIn(profile, workspace));
        }
        self.open_ai_document_link(
            koru_link::KoruLink::Bot {
                bot,
                name: String::new(),
            },
            false,
        )
    }

    fn open_found_page(&mut self, token: &str) -> bool {
        use crate::manage::Page;
        use koru_settings_ui::{AccountPage, FoundPage};
        let Some(page) = FoundPage::from_token(token) else {
            return false;
        };
        let opened = match page {
            FoundPage::Page(page) => {
                self.open_settings_page(page);
                true
            }
            FoundPage::Account(page) => {
                let profile = self.launcher_profile();
                self.open_manage(match (page, profile) {
                    (AccountPage::Cloud, _) => Page::Cloud,
                    (AccountPage::Devices, _) => Page::Devices,
                    (AccountPage::Profiles, Some(id)) => Page::Profile(id),
                    (AccountPage::Workspaces, Some(id)) => Page::Workspaces(id),
                    (AccountPage::Profiles | AccountPage::Workspaces, None) => Page::NewProfile,
                });
                true
            }
        };
        self.record_settings_page(page);
        opened
    }

    /// A terminal from Recent: the one still running in that folder, or
    /// another like it.
    fn reopen_terminal(&mut self, key: &str, folder: Option<String>) -> bool {
        let running = self
            .running_sessions(None)
            .find(|session| {
                crate::terminal_prefs::agent_key(&session.profile) == key
                    && (folder.is_none() || folder == session.working_directory)
            })
            .map(|session| session.id);
        if let Some(session) = running {
            return self.open_session_tab_for_existing(session);
        }
        let index = built_in_profiles()
            .iter()
            .position(|profile| crate::terminal_prefs::agent_key(&profile.id) == key);
        // A folder that is gone starts it where a new one starts.
        let folder = folder
            .map(std::path::PathBuf::from)
            .filter(|folder| folder.is_dir());
        index.is_some_and(|index| self.open_session_tab_for_profile_in(index, None, folder))
    }

    pub(super) fn start_new(&mut self, item: NewItem, words: Option<String>) -> bool {
        if item != NewItem::Bot {
            self.dismiss_bots_empty();
        }
        match item {
            NewItem::Document => self.new_tab(),
            NewItem::Chat => self.open_chat_with(words.as_deref(), false, None),
            NewItem::Task => {
                let page = self.task_page(self.default_list(), None);
                self.new_task_in(page)
            }
            NewItem::Bot => self.open_new_bot_dialog(),
            NewItem::Shell => self.start_terminal(ProfileKind::Shell),
            NewItem::AgentTerminal => self.start_terminal(ProfileKind::Agent),
        }
    }

    fn start_terminal(&mut self, kind: ProfileKind) -> bool {
        match self.default_profile(kind) {
            Some(index) => self.open_session_tab_where(index, None, None),
            // *Set up ▸*: no agent's command is on this computer.
            None if kind == ProfileKind::Agent => {
                self.open_settings_page(koru_settings_ui::PageId::AgentProviders)
            }
            None => self.open_profile_list(kind, None),
        }
    }

    /// A chat that has what was pasted. A note asks about it at once; without
    /// one the chat waits for the words.
    fn open_chat_about(&mut self, pasted: &Pasted, note: &str) -> bool {
        self.dismiss_bots_empty();
        let brought = match pasted {
            Pasted::Picture(picture) => Brought::Picture(picture.clone()),
            Pasted::Files(files) => Brought::Files(files.clone()),
            Pasted::Text(text) => Brought::Text(text.clone()),
        };
        let asks = !note.is_empty();
        self.open_chat_with(asks.then_some(note), asks, Some(brought))
    }

    /// A new chat, with `words` in its message box — and on their way, when
    /// that is what was asked for — and `brought` beside them.
    fn open_chat_with(
        &mut self,
        words: Option<&str>,
        send: bool,
        brought: Option<Brought>,
    ) -> bool {
        if !self.open_ai_chat_tab() {
            return false;
        }
        if let Some(chat) = self.tabs_mut().active_mut().view.chat_view_mut() {
            let chat = chat.dictation_surface_mut();
            if let Some(words) = words {
                chat.hand_words(words, send);
            }
            if let Some(brought) = brought {
                chat.bring(brought);
            }
        }
        true
    }

    /// Make the typed words into what was asked. A task is saved and the page
    /// stays, unless `open` asks to see it.
    fn create_from_words(&mut self, create: Create, open: bool) -> bool {
        match create {
            Create::Task { title, due } => {
                if !koru_features::tasks() || self.current_workspace().is_none() {
                    return false;
                }
                let due = due.map(|due| koru_time_zone::to_temporal(due.into()));
                let list = self.default_list();
                let landing = Landing::Saved {
                    title: title.clone(),
                    place: self.default_list_name(list),
                    target: self.task_page(list, due.as_ref()),
                    open,
                };
                // Saved from here, so another Enter must not save it twice.
                if let TabView::NewTab(page) = &mut self.tabs_mut().active_mut().view
                    && let Some(page) = page.surface_mut()
                {
                    page.clear_words();
                }
                self.queue_task_command_landing(
                    TaskCommand::Create {
                        title,
                        due,
                        list,
                        priority: None,
                        rank: None,
                    },
                    true,
                    Some(landing),
                );
                true
            }
            Create::Document { title } => {
                self.dismiss_bots_empty();
                self.record_jump();
                self.ask_pane(PaneRequest::CreateDocument(title))
            }
            Create::Ask { text } => {
                self.dismiss_bots_empty();
                self.open_chat_with(Some(&text), true, None)
            }
        }
    }

    fn run_command(&mut self, command: Command) -> bool {
        let from = self.command_on_page(command);
        match command {
            // By name they offer every one there is; the tiles start the usual.
            Command::NewShell => self.open_profile_list(ProfileKind::Shell, from),
            Command::NewBot => self.start_new(NewItem::Bot, None),
            Command::NewAgentTerminal => self.open_profile_list(ProfileKind::Agent, from),
            Command::NewCanvas => self.new_canvas(),
            Command::Socials => self.open_socials_tab(),
            Command::Import => self.open_import_list(from),
            Command::Welcome => self.open_welcome_tab(),
        }
    }

    /// Show what was saved, and act on a choice that waited for its workspace. One a turn, in the order
    /// they came, so that each finds the tab the last one left in front.
    pub(in crate::mainview) fn finish_waiting(&mut self, now: Instant) -> bool {
        let kept = self.finish_keeping();
        self.launched.waiting.retain(|waiting| now < waiting.until);
        let Some(next) = self
            .launched
            .waiting
            .iter()
            .position(|waiting| self.can_seat(&waiting.seat))
        else {
            return kept;
        };
        let Waiting { seat, .. } = self.launched.waiting.remove(next);
        // A window opened for a task shows it, rather than only saving it.
        let beside = matches!(seat.choice, Choice::Create(_));
        self.open_here(Seat { beside, ..seat })
    }

    fn can_seat(&self, seat: &Seat) -> bool {
        let Some(here) = self.current_workspace() else {
            return false;
        };
        if seat.workspace.is_some_and(|wanted| wanted != here) {
            return false;
        }
        // A workspace's Bots arrive a moment after it does.
        match &seat.choice {
            Choice::Bot { bot, .. } => self
                .explore
                .bots()
                .menu_row(koru_ai_core::bots::BotId::from_uuid(*bot))
                .is_some(),
            _ => true,
        }
    }

    /// While a choice or a save waits, the window looks again for what it
    /// waits for.
    pub(in crate::mainview) fn launcher_deadline(&self) -> Option<Instant> {
        const AGAIN: Duration = Duration::from_millis(50);
        let owed = !self.launched.waiting.is_empty() || !self.launched.keeping.is_empty();
        owed.then(|| Instant::now() + AGAIN)
    }

    /// The document is open here already, so going to it opens no tab: it is
    /// opened again all the same.
    fn record_reopened(&mut self, document: koru_core::DocumentId) {
        let open = self.panes.iter_groups().find_map(|(_, group)| {
            group
                .iter_tabs()
                .find(|tab| tab.document == Some(document))
                .map(|tab| tab.id)
        });
        if let Some(tab) = open {
            self.record_tab(tab);
        }
    }
}
