// SPDX-License-Identifier: MPL-2.0

//! Both halves of *Dock in Koru* in a window with tabs: the window of its own
//! that hands over its one tab, and the main window that takes it.

use std::time::{Duration, Instant};

use accesskit::{Action, Role};
use koru_editor::Editing;
use koru_session_protocol::SessionId;
use koru_workspace_host::accessibility::{ControlPart, Occurrence, SemanticNode};
use koru_workspace_host::{Docked, PagePlace};

use super::accessibility::{Shell, surface_of};
use super::*;

const DOCK: &str = "dock";

/// How long a docked session may still be held by the window it came from, and
/// how often it is asked for meanwhile.
const LETS_GO: Duration = Duration::from_secs(5);
const ASK_AGAIN: Duration = Duration::from_millis(100);

/// **A session on its way here from a window that is closing.**
///
/// That window lets go of it over its own connection, so this one can ask
/// first and be refused. Until it was let go the refusal means *not yet*, and
/// not that it is open somewhere else.
pub(super) struct HandedOver {
    session: SessionId,
    until: Instant,
    /// When to ask again, after a refusal.
    again: Option<Instant>,
}

/// What the one tab of a window of its own is, for docking it.
enum Holds {
    Page(NodeId),
    Chat,
    Session(SessionId),
}

impl MainView {
    /// What *Dock in Koru* would move. `None` when this window has nothing to
    /// move that way: with a second tab it is a window in its own right, and a
    /// tab that is not a thing of its own (Settings, New Tab) opens as easily
    /// in the other one.
    fn holds(&self) -> Option<Holds> {
        let mut tabs = self
            .panes
            .iter_groups()
            .flat_map(|(_, group)| group.tabs().iter());
        let tab = tabs.next()?;
        if tabs.next().is_some() {
            return None;
        }
        match &tab.view {
            TabView::AiChat(_) => Some(Holds::Chat),
            // Still starting: there is no session to attach to yet.
            TabView::Session(view) => view.session.map(Holds::Session),
            TabView::Leaf(_) | TabView::Canvas(_) if tab.document.is_some() => {
                tab.view.root().map(Holds::Page)
            }
            _ => None,
        }
    }

    /// Whether this is a window of its own with nothing asked for from it, so
    /// that a document somebody opened elsewhere has no place in it. One asked
    /// for here waits in `deferred_search_target`, or is landed by the shell's
    /// answer to the one who asked.
    pub(super) fn keeps_to_itself(&self) -> bool {
        self.dock.offered() && self.deferred_search_target.is_none() && self.holds().is_some()
    }

    /// Where the button stands: right of the tabs, left of the Offline chip
    /// when there is one.
    pub(super) fn dock_rect(&self) -> Option<Rect> {
        if !self.dock.offered() || self.holds().is_none() {
            return None;
        }
        let cap = self.regions.caption;
        let strip = koru_shell_chrome::caption::tab_strip_with_leading(
            cap,
            WINDOW_BUTTONS,
            CONTEXT_TOGGLE,
            reminder_bell(),
            self.leading(),
        );
        let right =
            self.offline_chip().map_or(strip.x + strip.w, |chip| chip.x) - crate::dock_button::GAP;
        self.dock
            .rect(Rect::new(strip.x, cap.y, strip.w, cap.h), right)
    }

    pub(super) fn dock_tooltip(&self) -> Option<TooltipContent> {
        const DOCK_TIP: u64 = 0x444f_434b;
        Some(TooltipContent::new(
            DOCK_TIP,
            self.dock_rect()?,
            koru_i18n::t(crate::format::lang(), koru_i18n::Key::DockInKoruHint),
        ))
    }

    pub(crate) fn docked(&mut self) -> Option<Docked> {
        Some(match self.holds()? {
            Holds::Page(page) => Docked::Page {
                page,
                at: match &self.tabs().active_tab().view {
                    TabView::Leaf(leaf) => place_in(leaf),
                    _ => None,
                },
            },
            Holds::Chat => Docked::Tab(Box::new(std::mem::replace(
                self.tabs_mut().active_mut(),
                Tab::welcome(),
            ))),
            Holds::Session(session) => {
                // Closing the tab lets go of the session, which goes on
                // running; the main window attaches to it by its id.
                let active = self.tabs().active();
                self.close(active);
                Docked::Session(session)
            }
        })
    }

    pub(crate) fn keep_docked(&mut self, item: Docked) {
        if let Docked::Tab(tab) = item
            && let Ok(tab) = tab.downcast::<Tab>()
        {
            *self.tabs_mut().active_mut() = *tab;
            self.mark_tab_widths_stale();
        }
    }

    pub(crate) fn dock_item(
        &mut self,
        ws: &WorkspaceDoc,
        item: Docked,
        replace: bool,
    ) -> Option<Docked> {
        // It is what the person was typing into a moment ago.
        self.explore.clear_focus();
        self.ai_focused = false;
        let left = match item {
            Docked::Page { page, at } => {
                View::restore_tab(self, ws, page);
                if let Some(at) = at
                    && self.document_root() == Some(page)
                {
                    self.go_to_place(at);
                }
                None
            }
            Docked::Task { document, node } => {
                let target = koru_workspace_host::TasksTarget::Task { document, node };
                if !View::open_tasks_target(self, target, None)
                    && let Some(root) = koru_workspace::document_root(ws)
                {
                    View::restore_tab(self, ws, root);
                }
                None
            }
            Docked::Session(session) => {
                self.handed_over = Some(HandedOver {
                    session,
                    until: Instant::now() + LETS_GO,
                    again: None,
                });
                View::open_session_tab(self, session);
                None
            }
            Docked::Tab(tab) => match tab.downcast::<Tab>() {
                Ok(tab) => self
                    .dock_chat(*tab, replace)
                    .map(|tab| Docked::Tab(Box::new(tab))),
                Err(other) => Some(Docked::Tab(other)),
            },
        };
        if left.is_none() {
            // In view in a strip that is already full.
            self.ensure_tab_visible(self.tabs().active());
        }
        left
    }

    /// The caret and what is in view, as they were in the other window. That
    /// one can have another width, so the caret's row is brought into view.
    fn go_to_place(&mut self, at: PagePlace) {
        let view = self.tabs_mut().active_view();
        view.set_scroll(at.scroll);
        view.reveal(at.row);
        view.restore_insertion(at.caret, at.selection);
    }

    /// Take a chat tab as it stands: its messages, where it is scrolled to and
    /// what is typed into it. Where the chat is open here already there is one
    /// view of it in the end, and the typed text decides which: the one with
    /// text in it. With different text in both, the tab is given back unless
    /// `replace`.
    fn dock_chat(&mut self, mut tab: Tab, replace: bool) -> Option<Tab> {
        let chat = tab.view.chat_id();
        let here = chat.and_then(|chat| self.chat_tab_showing(chat));
        self.record_jump();
        let Some((path, index)) = here else {
            self.tabs_mut().push(tab);
            self.mark_tab_widths_stale();
            self.size_visible_groups();
            return None;
        };
        let theirs = unsent(&mut tab);
        let mine = self
            .panes
            .group_mut(&path)
            .and_then(|group| group.tabs_mut().get_mut(index))
            .and_then(unsent);
        if theirs.is_some() && mine.is_some() && theirs != mine && !replace {
            return Some(tab);
        }
        self.panes.set_focus(path);
        let _ = self.select(index);
        if theirs.is_some()
            && let Some(view) = self.tabs_mut().get_mut(index)
        {
            view.view = tab.view;
            self.mark_tab_widths_stale();
            self.size_visible_groups();
        }
        None
    }

    pub(super) fn dock_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        let at = self.dock_rect()?;
        Some(
            SemanticNode::new(cx.surface(DOCK, ControlPart::ROOT), Role::Button)
                .with_label(koru_i18n::t(cx.lang, koru_i18n::Key::DockInKoru))
                .with_description(koru_i18n::t(cx.lang, koru_i18n::Key::DockInKoruHint))
                .with_bounds(at)
                .with_action(Action::Click),
        )
    }

    pub(super) fn dock_action(&mut self, target: Occurrence, action: Action) -> bool {
        if surface_of(target) != Some(DOCK) || action != Action::Click || self.dock_rect().is_none()
        {
            return false;
        }
        self.dock.press();
        true
    }
}

impl MainView {
    /// The session host refused `session` because a window still has it.
    /// `true` when that is the window it is coming from, and it is asked for
    /// again soon.
    pub(super) fn still_handed_over(&mut self, session: SessionId, now: Instant) -> bool {
        match &mut self.handed_over {
            Some(coming) if coming.session == session && now < coming.until => {
                coming.again = Some(now + ASK_AGAIN);
                self.session_attaching = None;
                true
            }
            _ => false,
        }
    }

    pub(super) fn handed_over_deadline(&self) -> Option<Instant> {
        self.handed_over.as_ref()?.again
    }

    /// Ask again when it is time, as long as its tab is the one this window
    /// shows.
    pub(super) fn ask_for_handed_over(&mut self, now: Instant) -> bool {
        let Some(coming) = &mut self.handed_over else {
            return false;
        };
        if coming.again.is_none_or(|at| now < at) {
            return false;
        }
        coming.again = None;
        let session = coming.session;
        match self.session_tab_for(session) {
            Some(tab) if self.session_settled == Some(tab) => self.take_session_controller(tab),
            _ => {
                self.handed_over = None;
                false
            }
        }
    }
}

/// Where the person is in `page`, when the caret is in it.
pub(crate) fn place_in(page: &impl Editing) -> Option<PagePlace> {
    let body = page.body();
    let row = body.focused()?;
    let range = row.range();
    Some(PagePlace {
        row: body.focused_id()?,
        caret: row.caret(),
        selection: (!range.is_empty()).then_some((range.start, range.end)),
        scroll: page.view().scroll,
    })
}

/// What is typed into a chat tab and not sent. Attachments without words are
/// something too, and have no text to compare.
fn unsent(tab: &mut Tab) -> Option<String> {
    tab.view.chat_view_mut()?.unsent()
}

#[cfg(test)]
mod tests;
