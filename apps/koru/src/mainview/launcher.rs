// SPDX-License-Identifier: MPL-2.0

//! The window's half of the Launcher: a New Tab's page, and the panel over the
//! window.
//!
//! The surface is [`koru_search_ui`]'s and knows no tab. What is here is the
//! wiring: what the window tells it ([`MainView::feed_launchers`]), and what
//! each choice opens ([`chosen`]).
//!
//! **Whatever opens takes a New Tab's place.** The strip does that for a new
//! tab (`TabElement::gives_way`); a choice that leads to a tab already open
//! closes the New Tab it was made on. Opening *beside* is the same rule with a
//! New Tab put in a new pane first, so every way of opening something works in
//! a split without knowing of splits.

use std::time::{Duration, Instant};

use koru_core::WorkspaceId;
use koru_draw::geometry::Rect;
use koru_editor::SplitSide;
use koru_i18n::{Key as Word, t};
use koru_search_ui::{Command, Create, Disposition, NewDefaults, NewItem};
use koru_session_profiles::built_in_profiles;
use koru_session_protocol::{ProfileKind, SessionSummary};
use koru_workspace_host::tasks::TaskCommand;
use koru_workspace_host::{PaneRequest, SearchTargetDisposition, View};

use super::context_menu::{self, Anchor as MenuAnchor, MenuSubject};
use super::tab::{Tab, TabView};
use super::{Landing, MainView};
use crate::panes::explore::rail::RailTarget;
use crate::search::{Choice, Feed};

pub(crate) mod arrived;
mod chosen;
pub(crate) mod host;
mod pasted;
#[cfg(test)]
mod tests;

/// How long a choice waits for its workspace to open, before it is dropped.
const ARRIVE_WITHIN: Duration = Duration::from_secs(30);

/// What the window keeps for the Launcher between turns.
#[derive(Default)]
pub(super) struct Launched {
    /// Asks for another window, each with what it opens on.
    windows: Vec<Option<Seat>>,
    pub(super) chats: Option<super::chats_window::Open>,
    pub(super) floating: bool,
    pub(super) float_request: Option<(WorkspaceId, koru_workspace_host::FloatCommand)>,
    /// Choices this window cannot act on yet, in the order they came.
    waiting: Vec<Waiting>,
    /// What was pasted and is on its way to the Store.
    keeping: Vec<pasted::Keeping>,
    /// The agent a terminal was last started with here.
    pub(super) last_agent: Option<String>,
}

/// What another window opens on.
pub(crate) struct Seat {
    choice: Choice,
    beside: bool,
    /// The workspace it belongs to; `None` is whichever the window opens on.
    workspace: Option<WorkspaceId>,
    /// What it is answered by, when it was started outside Koru.
    arrival: Option<crate::agent::Arrival>,
}

impl Seat {
    fn on(choice: Choice) -> Self {
        Self {
            choice,
            beside: false,
            workspace: None,
            arrival: None,
        }
    }
}

struct Waiting {
    seat: Seat,
    until: Instant,
}

impl MainView {
    // ------------------------------------------------------------ opening it

    /// `Ctrl+T`, the strip's `+` and the sidebar's New: a New Tab, or the one
    /// this strip already has.
    ///
    /// **One New Tab in a strip.** A second is the same page again, so the
    /// one that is open comes to the front as it is, with what was typed in
    /// it. Each pane of a split has its own strip and so its own.
    pub(crate) fn open_new_tab(&mut self) -> bool {
        self.dismiss_settings_menus();
        self.nested = None;
        self.submenu = None;
        self.menu = None;
        self.place_chooser = None;
        self.tooltip.clear();
        self.dismiss_bots_empty();
        self.explore.clear_focus();
        self.ai_focused = false;
        let open = self
            .tabs()
            .iter()
            .position(|tab| matches!(tab.view, TabView::NewTab(_)) && tab.draft.is_none());
        match open {
            Some(index) => {
                let _ = self.select(index);
            }
            None => {
                self.record_jump();
                self.tabs_mut().push_beside(Tab::new_tab());
                self.slides_mut().clear();
                self.mark_tab_widths_stale();
                self.size_visible_groups();
            }
        }
        self.ensure_tab_visible(self.tabs().active());
        self.freshen_launchers();
        self.feed_launchers();
        true
    }

    /// Ask, off the loop thread, which terminal programs are here: the tiles
    /// name the one each would start.
    pub(super) fn freshen_launchers(&mut self) {
        self.profile_probe.refresh(self.agent.wake_proxy());
    }

    /// `Ctrl+N`: another window, on an empty New Tab.
    pub(super) fn ask_new_window(&mut self) -> bool {
        self.launched.windows.push(None);
        true
    }

    pub(crate) fn take_new_window(&mut self) -> Option<Option<Seat>> {
        (!self.launched.windows.is_empty()).then(|| self.launched.windows.remove(0))
    }

    /// This window was opened by another: on a New Tab, and then on what was
    /// chosen there.
    pub(crate) fn seat(&mut self, seat: Option<Seat>) {
        self.tabs_mut().push(Tab::new_tab());
        self.close_welcome_floor();
        self.mark_tab_widths_stale();
        self.size_visible_groups();
        self.freshen_launchers();
        if let Some(seat) = seat {
            self.take_seat(seat);
        }
    }

    /// The Welcome page a window is built on, when another tab has joined it.
    fn close_welcome_floor(&mut self) {
        let welcome = self
            .tabs()
            .iter()
            .position(|tab| matches!(tab.view, TabView::Welcome(_)) && tab.whats_new.is_none());
        if let Some(index) = welcome
            && self.tabs().len() > 1
        {
            self.tabs_mut().close(index);
        }
    }

    // -------------------------------------------------------- what it is told

    /// Tell the Launchers on screen where they are and what the window knows.
    /// Nothing is read: every fact is in memory, and one that has not changed
    /// is not handed over again.
    pub(super) fn feed_launchers(&mut self) -> bool {
        let showing = self
            .panes
            .iter_groups()
            .any(|(_, group)| matches!(group.active_tab().view, TabView::NewTab(_)));
        if !showing && (self.search.is_none() || self.search_only) {
            return false;
        }
        let Some((_, profile, workspaces, current)) = &self.pane_context else {
            return false;
        };
        let place = current.and_then(|id| {
            workspaces
                .iter()
                .find(|workspace| workspace.id == id)
                .map(|workspace| (*profile, id, workspace.name.clone()))
        });
        let home = place.as_ref().map(|(profile, id, _)| (*profile, *id));
        let feed = self.launcher_feed(home.map(|(_, workspace)| workspace));
        let mut changed = false;
        if let Some(search) = self.search.as_mut()
            && !self.search_only
        {
            changed |= search.feed(home, &feed);
        }
        for (_, group) in self.panes.iter_groups_mut() {
            if let TabView::NewTab(page) = &mut group.active_mut().view {
                changed |= page.bind(&place);
                if let Some(surface) = page.surface_mut() {
                    changed |= surface.feed(home, &feed);
                }
            }
        }
        changed
    }

    fn launcher_feed(&self, workspace: Option<WorkspaceId>) -> Feed {
        let mut places: Vec<_> = self
            .running_sessions(None)
            .map(|session| {
                let glyph = match session_kind(session) {
                    ProfileKind::Agent => koru_draw::icons::CODE,
                    _ => koru_draw::icons::TERMINAL,
                };
                crate::search::session_place(session.id, session.display_name.clone(), glyph)
            })
            .collect();
        if let Some(workspace) = workspace {
            places.push(crate::search::library_home_place(workspace));
            if koru_features::tasks() {
                places.extend(crate::search::queue_places(workspace));
            }
            if koru_features::code() {
                places.extend(
                    self.explore
                        .agent_menu_projects()
                        .into_iter()
                        .map(|(id, name)| crate::search::project_place(workspace, id, name)),
                );
            }
            if crate::bots::shown() {
                places.extend(self.explore.bots().bots().iter().map(|bot| {
                    crate::search::bot_place(
                        workspace,
                        bot.id.as_uuid(),
                        bot.name.clone(),
                        bot.avatar,
                    )
                }));
            }
        }
        let label = |kind| -> Option<String> {
            self.default_profile(kind)
                .map(context_menu::terminal_profile_label)
        };
        Feed {
            places,
            defaults: workspace.map(|_| NewDefaults {
                task_list: self.default_list_name(self.default_list()),
                shell: label(ProfileKind::Shell)
                    .unwrap_or_else(|| t(crate::format::lang(), Word::LchShell).to_owned()),
                agent_terminal: label(ProfileKind::Agent),
            }),
            pins: self.pinned_rows(),
            files: self.recent_directory_files(),
        }
    }

    /// The files on disk this window opened lately, for Recent, each with the
    /// workspace its folder belongs to. A file whose folder the registry no
    /// longer lists is left out.
    pub(super) fn recent_directory_files(&self) -> Vec<koru_search_ui::DirectoryRecent> {
        let Some(snapshot) = &self.directory_ui.snapshot else {
            return Vec::new();
        };
        self.directory_files
            .recents
            .as_slice()
            .iter()
            .filter_map(|file| {
                let root = snapshot
                    .roots
                    .iter()
                    .find(|binding| binding.root.id == file.root())?;
                let target = koru_api_client::directory_roots::DirectoryTarget {
                    root: file.root(),
                    relative: file.relative_path().clone(),
                };
                let place = root
                    .root
                    .path
                    .to_path_buf()
                    .ok()
                    .and_then(|path| {
                        path.file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                    })
                    .unwrap_or_default();
                Some(koru_search_ui::DirectoryRecent {
                    workspace: root.root.workspace,
                    name: super::directory_files::file_name(&target),
                    target,
                    place,
                })
            })
            .collect()
    }

    /// The shells and agents running for this window to go to: the
    /// terminals the Projects navigator would list
    /// ([`terminal_to_go_to`](crate::code::projection::terminal_to_go_to)),
    /// an agent's only while Agents is on. A chat's own process is its chat.
    ///
    /// `run_claimed` leaves out the sessions those Runs own. The launcher
    /// passes `None` and lists them, as it always has; the `@` picker passes
    /// the window's Runs, as the navigator does.
    pub(super) fn running_sessions<'a>(
        &'a self,
        run_claimed: Option<&'a std::collections::HashSet<koru_session_protocol::SessionId>>,
    ) -> impl Iterator<Item = &'a SessionSummary> {
        self.explore.agent_sessions().iter().filter(move |session| {
            crate::code::projection::terminal_to_go_to(session, run_claimed)
                && (session_kind(session) != ProfileKind::Agent || koru_features::agents())
        })
    }

    // ---------------------------------------------------------- the defaults

    /// The list a new task goes to here. `None` is the Inbox, and so is a list
    /// that is gone.
    fn default_list(&self) -> Option<koru_core::ids::ListId> {
        let workspace = self.current_workspace()?;
        let stored = self
            .delegate_folder
            .authoritative()
            .default_task_lists
            .get(&workspace.to_string())?;
        let list = koru_core::ids::ListId::parse(stored)?;
        self.list_table
            .iter()
            .any(|node| node.entry.id == list)
            .then_some(list)
    }

    fn default_list_name(&self, list: Option<koru_core::ids::ListId>) -> String {
        list.and_then(|id| {
            self.list_table
                .iter()
                .find(|node| node.entry.id == id)
                .map(|node| node.entry.name.clone())
        })
        .unwrap_or_else(|| t(crate::format::lang(), Word::HomeInbox).to_owned())
    }

    /// The page a task shows on: its list's, or the queue its date puts it in.
    fn task_page(
        &self,
        list: Option<koru_core::ids::ListId>,
        due: Option<&koru_core::time::Temporal>,
    ) -> RailTarget {
        if let Some(list) = list {
            return RailTarget::List(list);
        }
        RailTarget::Bucket(Self::rail_bucket(koru_core::tasks::bucket(
            due,
            koru_core::attributes::Lifecycle::Open,
            None,
            koru_core::time::DateOnly::new(self.tasks_today()),
            &koru_editor::utils::zone::SystemZone::detect(),
        )))
    }

    /// The terminal a tile starts, by its place in the catalogue: the one
    /// chosen in Settings, else — for an agent — the last one started here,
    /// else the first whose program is on this computer.
    pub(super) fn default_profile(&self, kind: ProfileKind) -> Option<usize> {
        let stored = self.delegate_folder.authoritative();
        let shell = crate::terminal_prefs::default_shell();
        let (chosen, last) = match kind {
            ProfileKind::Agent => (
                stored.default_agent_terminal.as_deref(),
                self.launched.last_agent.as_deref(),
            ),
            _ => (shell.as_deref(), None),
        };
        let preferred: Vec<_> = chosen.into_iter().chain(last).collect();
        koru_session_profiles::TerminalChoice {
            preferred: &preferred,
            order: &stored.agent_order,
            disabled: &stored.disabled_agents,
        }
        .pick(kind, |index| self.profile_probe.row_enabled(index))
    }

    /// The profile the window is on.
    pub(super) fn launcher_profile(&self) -> Option<koru_core::ProfileId> {
        self.pane_context
            .as_ref()
            .map(|(_, profile, _, _)| *profile)
    }

    // ------------------------------------------------- shared with other menus

    /// What to import: files, then each content format.
    fn open_import_list(&mut self, from: Option<Rect>) -> bool {
        self.open_list(context_menu::import_menu_items(), from)
    }

    /// The profiles of `kind`, as a list.
    ///
    /// **Agents end in *Manage…*** (product decision, 2026-11-05): only
    /// installed agents are listed, so the way to install another is the
    /// list's last row, and a machine with none still gets a row that does
    /// something.
    fn open_profile_list(&mut self, kind: ProfileKind, from: Option<Rect>) -> bool {
        let items = match kind {
            ProfileKind::Agent => {
                let mut items = context_menu::agent_profile_items();
                if !items.is_empty() {
                    items.push(context_menu::MenuAction::Divider);
                }
                items.push(context_menu::MenuAction::ManageAgents);
                items
            }
            _ => context_menu::shell_profile_items(),
        };
        self.open_list(items, from)
    }

    /// The agent profiles on their own: the tray's *Agents ▸ New*.
    pub(super) fn open_agent_profiles(&mut self) -> bool {
        self.open_profile_list(ProfileKind::Agent, None)
    }

    /// Where `command` is on the New Tab in front.
    fn command_on_page(&self, command: Command) -> Option<Rect> {
        let TabView::NewTab(page) = &self.tabs().active_tab().view else {
            return None;
        };
        let place = page.surface()?.place_of(command)?;
        let view = self.focused_view_rect();
        Some(Rect::new(
            view.x + place.x,
            view.y + place.y,
            place.w,
            place.h,
        ))
    }

    /// A list at the row or link it was asked `from`; in the middle of the
    /// window when that is gone.
    fn open_list(&mut self, items: Vec<context_menu::MenuAction>, from: Option<Rect>) -> bool {
        let (at, anchor) = match from {
            Some(from) => ((from.x, from.y), MenuAnchor::Button { height: from.h }),
            None => (
                (self.viewport.0 * 0.5, self.viewport.1 * 0.5),
                MenuAnchor::Centre,
            ),
        };
        self.open_subject_menu_hung(MenuSubject::NewTab, items, at, anchor)
    }

    /// `target`'s Tasks page in front, with the caret in its *Add a task* row.
    pub(crate) fn new_task_in(&mut self, target: RailTarget) -> bool {
        let opened = self.open_tasks_tab(target, false);
        if opened && let TabView::Tasks(view) = &mut self.tabs_mut().active_mut().view {
            view.begin_capture();
        }
        opened
    }
}

pub(super) fn session_kind(session: &SessionSummary) -> ProfileKind {
    koru_session_profiles::resolve(&session.profile)
        .map_or(ProfileKind::Custom, |profile| profile.kind)
}
