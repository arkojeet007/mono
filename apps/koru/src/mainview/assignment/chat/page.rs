// SPDX-License-Identifier: MPL-2.0
//! A page is the owner, independent of the workspace selected in Explore.
//! The page and its workspace own the visit, controls and keyboard route.
mod input;
mod paint;
mod semantics;
#[cfg(test)]
mod tests;

use super::*;
use crate::{
    bots::queue::small::{Request, SmallChatView},
    bots_hub::{Interest, Listener, Scope},
    mainview::{Editing, chat_requests::ChatHost, chat_status},
};
use koru_ai_core::bots::{
    queue::{self, CardId},
    references::LinkState,
};
use koru_ai_ui::small_chat::{Control, Header, Host};
use koru_api_client::bot_routines;
use koru_core::schema::WorkspaceDoc;
use koru_draw::{el::TextCache, geometry::Rect, theme::Ink};
use koru_i18n::{Lang, t};
use koru_workspace_host::View;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Owner {
    tab: u64,
    scope: Scope,
    document: Option<DocumentId>,
}

#[derive(Default)]
pub(super) struct Page {
    owner: Option<Owner>,
    rows: Vec<ReferenceSummary>,
    revision: Option<u64>,
    bubble: Option<Bubble>,
    visit: Option<Visit>,
    focus: Option<Focus>,
    hover: bool,
    pressed: bool,
    cache: TextCache,
    // Layout is committed by paint. Input never makes up a new rectangle.
    bounds: Option<paint::Bounds>,
    panel: Option<Rect>,
    nonce: Uuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Focus {
    Bubble,
    Chat,
}

struct Visit {
    thread: ChatId,
    opening: Uuid,
    require_origin: bool,
    live: Option<Live>,
}

struct Live {
    view: Box<SmallChatView>,
    bot: RosterBot,
    borrowed: Option<u64>,
    cards: Cards,
}

// The Hub owns the clock. The page only listens while its authorized
// conversation is mounted. Never hydrate another thread to find our card.
#[derive(Default)]
struct Cards {
    listener: Option<Listener>,
    stamp: Option<queue::Stamp>,
    more: Pending<Option<CardId>>,
    next: Option<CardId>,
    seen: Option<CardId>,
    follow_up: bool,
}

fn page_card(rows: &queue::Rows, thread: ChatId) -> Option<CardId> {
    rows.rows
        .iter()
        .map(|r| r.first)
        .find(|a| a.thread == thread.as_uuid() && !matches!(a.order.id, CardId::Result(_)))
        .map(|a| a.order.id)
}

impl Cards {
    fn refresh(&mut self, scope: Scope, thread: ChatId, rows: &queue::Rows) {
        if self.stamp == Some(rows.stamp) {
            return;
        }
        self.stamp = Some(rows.stamp);
        self.more = None;
        self.next = page_card(rows, thread);
        if self.next.is_none()
            && rows.total.to_answer > 0
            && let Some(mut cursor) = rows.next
        {
            let stamp = rows.stamp;
            self.more = background(move |client| {
                while cursor.stamp == stamp {
                    let request = queue::Waiting {
                        workspace: scope.workspace,
                        include_global: stamp.membership.is_some(),
                        filter: None,
                        cursor: Some(cursor),
                    };
                    let bot_routines::Response::Waiting { page } = client
                        .ai()
                        .bot_routine(&bot_routines::Command::Waiting(request))
                        .map_err(|e| work::failure(&e.code))?
                    else {
                        return Err(Key::AssignUnavailable);
                    };
                    if page.stamp != stamp {
                        return Err(Key::AssignUnavailable);
                    }
                    if let Some(id) = page_card(&page, thread) {
                        return Ok(Some(id));
                    }
                    let Some(next) = page.next else {
                        return Ok(None);
                    };
                    if next.after <= cursor.after {
                        return Err(Key::AssignUnavailable);
                    }
                    cursor = next;
                }
                Err(Key::AssignUnavailable)
            });
        }
    }
    fn maintain(&mut self, thread: ChatId, view: &mut SmallChatView, covered: bool) -> bool {
        if let Some(listener) = &self.listener
            && let Some(update) = listener.take()
        {
            if let Some(rows) = update
                .snapshot
                .as_ref()
                .and_then(|s| s.waiting.as_ref())
                .filter(|_| update.problem.is_none())
            {
                self.refresh(listener.scope, thread, rows);
            } else {
                self.stamp = None;
                self.more = None;
                self.next = None;
            }
        }
        if let Some(Ok(next)) = poll(&mut self.more) {
            self.next = next;
        }
        if let Some(id) = self.next
            && !covered
            && !view.showing_card()
            && self.seen != Some(id)
        {
            if self.follow_up {
                self.follow_up = false;
                self.seen = Some(id);
            } else if view.attach(thread, id) {
                self.seen = Some(id);
                return true;
            }
        }
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Bubble {
    thread: ChatId,
    avatar: u8,
    name: String,
    waiting: usize,
    working: bool,
    unread: bool,
}

fn newest(summary: &ReferenceSummary) -> u64 {
    summary.newest_reply.as_ref().map_or(0, |r| r.position)
}

fn belongs(
    summary: &ReferenceSummary,
    scope: Scope,
    mut present: impl FnMut(DocumentId, Uuid) -> bool,
) -> bool {
    let ReferenceTarget::Conversation { thread } = summary.target else {
        return false;
    };
    let Some(origin) = &summary.origin else {
        return false;
    };
    origin.workspace_id == scope.workspace.as_uuid()
        && summary.link_state != Some(LinkState::Unlinked)
        && origin
            .document_id
            .is_some_and(|doc| present(DocumentId::from_uuid(doc), thread.as_uuid()))
}

fn header(summary: &ReferenceSummary, bot: &RosterBot, lang: Lang) -> Header {
    let status = t(
        lang,
        match summary.status {
            ReferenceStatus::NeedsYou => Key::AssignmentNeedsYou,
            ReferenceStatus::Working => Key::AssignmentWorking,
            ReferenceStatus::Stopped => Key::AssignmentStopped,
            ReferenceStatus::Failed => Key::AssignmentFailed,
            ReferenceStatus::Replied => Key::AssignmentReplied,
            _ => Key::AssignmentPaneThread,
        },
    );
    let output = summary.primary_artifact.as_ref().map(|a| {
        let title = if a.title.trim().is_empty() {
            t(lang, Key::AssignmentUntitledDocument)
        } else {
            a.title.as_str()
        };
        if summary.artifact_count > 1 {
            format!("{title} +{}", summary.artifact_count - 1)
        } else {
            title.to_owned()
        }
    });
    let member = summary
        .participants
        .iter()
        .find(|p| p.bot_id == bot.id.as_uuid() && p.active && !p.deleted);
    let name = member.map_or(bot.name.as_str(), |p| p.name.as_str());
    Header {
        host: Host::Page { output },
        title: summary.title.clone(),
        bot: name.to_owned(),
        avatar: member.and_then(|p| p.avatar).unwrap_or(bot.avatar),
        room_avatar: None,
        status: format!("{name} · {status}"),
        ink: if summary.status == ReferenceStatus::NeedsYou {
            Ink::Accent
        } else {
            Ink::Secondary
        },
    }
}

impl Page {
    pub(super) fn live(&self) -> Option<&SmallChatView> {
        Some(&self.visit.as_ref()?.live.as_ref()?.view)
    }
    pub(super) fn live_mut(&mut self) -> Option<&mut SmallChatView> {
        Some(&mut self.visit.as_mut()?.live.as_mut()?.view)
    }

    fn project(&mut self, force: bool) -> bool {
        let open = self.visit.as_ref().map(|v| v.thread);
        if !force && self.rows.is_empty() {
            return false;
        }
        let next = chat_status::with_replies(|book, revision| {
            if !force && self.revision == Some(revision) {
                return None;
            }
            self.revision = Some(revision);
            let mut waiting = 0;
            let mut working = false;
            let mut unread = false;
            let mut top = None;
            for s in &self.rows {
                let thread = s.target.thread();
                let fresh = book.unread(thread, newest(s));
                let needs = matches!(
                    s.status,
                    ReferenceStatus::NeedsYou | ReferenceStatus::Failed
                );
                let busy = s.status == ReferenceStatus::Working;
                waiting += usize::from(needs);
                working |= busy;
                unread |= fresh;
                if !(needs || busy || fresh || open == Some(thread)) {
                    continue;
                }
                let rank = (needs, busy, fresh, s.updated_at_ms, thread.as_uuid());
                if top.is_none_or(|(previous, _)| rank > previous) {
                    top = Some((rank, s));
                }
            }
            Some(top.map(|(_, s)| {
                let member = s.participants.iter().find(|b| b.active && !b.deleted);
                Bubble {
                    thread: s.target.thread(),
                    avatar: member.and_then(|b| b.avatar).unwrap_or_default(),
                    name: member.map_or_else(|| s.title.clone(), |b| b.name.clone()),
                    waiting,
                    working,
                    unread,
                }
            }))
        });
        let Some(next) = next else { return false };
        if next == self.bubble {
            return false;
        }
        if next.as_ref().map(|x| x.thread) != self.bubble.as_ref().map(|x| x.thread) {
            self.nonce = Uuid::new_v4();
            self.bounds = None;
            self.hover = false;
            if next.is_none() {
                self.focus = None;
            }
        }
        self.bubble = next;
        true
    }
}

impl MainView {
    pub(super) fn page_owner_current(&self) -> bool {
        let Some(owner) = self.assignment_slot.page.owner else {
            return false;
        };
        let tab = self.tabs().active_tab();
        owner.tab == tab.id
            && owner.document == tab.edits().or_else(|| tab.view.tasks()?.page_document())
            && self.bots_scope(WorkspaceId::from_uuid(owner.scope.workspace.as_uuid()))
                == Some(owner.scope)
            && self.assignment_slot.current.as_ref().is_none_or(|p| {
                p.tab == owner.tab
                    && p.workspace == Some(WorkspaceId::from_uuid(owner.scope.workspace.as_uuid()))
                    && (!p.workspace_owned || p.workspace == self.current_workspace())
            })
    }

    fn page_present(&self, owner: Owner, summary: &ReferenceSummary) -> bool {
        belongs(summary, owner.scope, |document, thread| {
            (owner.document == Some(document)
                && self.active_editing_leaf_ref().is_some_and(|leaf| {
                    Editing::body(leaf)
                        .assignment_threads()
                        .any(|id| id == thread)
                }))
                || self.tabs().active_tab().view.tasks().is_some_and(|tasks| {
                    tasks.assignment_sources().into_iter().any(|(w, d, id)| {
                        w.as_uuid() == owner.scope.workspace.as_uuid()
                            && d == document
                            && id == thread
                    })
                })
        })
    }

    pub(crate) fn dismiss_stale_page_chat(&mut self) -> bool {
        if self.assignment_slot.page.owner.is_none() || self.page_owner_current() {
            return false;
        }
        self.finish_page_chat(false, false);
        *self.assignment_slot.page = Page::default();
        true
    }

    /// Drop links as soon as the local page changes, even when another
    /// pill is still waiting for the next summary read. Never add a link
    /// until its own authorized summary arrives.
    pub(crate) fn recheck_page_sources(&mut self) -> bool {
        let p = &self.assignment_slot.page;
        let Some(owner) = p.owner else { return false };
        if p.rows.is_empty() || owner.tab != self.tabs().active_tab().id {
            return false;
        }
        let rows = std::mem::take(&mut self.assignment_slot.page.rows);
        self.sync_page_chat(Some(owner.scope), owner.document, Some(&rows))
    }

    pub(crate) fn page_summary(&self, thread: Uuid) -> Option<&ReferenceSummary> {
        if !self.page_owner_current() {
            return None;
        }
        self.assignment_slot
            .page
            .rows
            .iter()
            .find(|s| s.target.thread().as_uuid() == thread)
    }

    /// Any entry point that opens this conversation in a tab transfers
    /// the same editor, even a second gesture outside the compact header.
    pub(crate) fn page_showing(&self, chat: ChatId) -> bool {
        self.assignment_slot
            .page
            .visit
            .as_ref()
            .is_some_and(|v| v.thread == chat && v.live.is_some())
    }

    /// Only the active projection participates. The editor index includes
    /// off-screen pills. A pasted copy still opens via the ordinary pill.
    pub(crate) fn sync_page_chat(
        &mut self,
        scope: Option<Scope>,
        document: Option<DocumentId>,
        items: Option<&[ReferenceSummary]>,
    ) -> bool {
        let owner = scope.map(|scope| Owner {
            tab: self.tabs().active_tab().id,
            scope,
            document,
        });
        let mut changed = self.dismiss_stale_page_chat();
        if self.assignment_slot.open()
            && self.page_owner_current()
            && owner != self.assignment_slot.page.owner
        {
            // A Room opened from Chats can be above a non-document tab.
            // The observer has no originating page to subscribe to there.
            return changed;
        }
        if owner != self.assignment_slot.page.owner {
            self.finish_page_chat(false, false);
            *self.assignment_slot.page = Page {
                owner,
                ..Default::default()
            };
            changed = true;
        }
        let Some(owner) = owner.filter(|_| self.page_owner_current()) else {
            return changed;
        };
        let Some(items) = items else {
            return self.assignment_slot.page.project(false) | changed;
        };
        let mut present = std::collections::HashSet::new();
        if let Some(doc) = document
            && let Some(leaf) = self.active_editing_leaf_ref()
        {
            present.extend(Editing::body(leaf).assignment_threads().map(|id| (doc, id)));
        }
        if let Some(tasks) = self.tabs().active_tab().view.tasks() {
            present.extend(
                tasks
                    .assignment_sources()
                    .into_iter()
                    .filter(|(w, _, _)| w.as_uuid() == owner.scope.workspace.as_uuid())
                    .map(|(_, d, id)| (d, id)),
            );
        }
        let rows: Vec<_> = items
            .iter()
            .filter(|s| belongs(s, owner.scope, |d, id| present.remove(&(d, id))))
            .cloned()
            .collect();
        for summary in &rows {
            chat_status::reply_unread(summary.target.thread(), newest(summary), false);
        }
        if let Some(v) = self.assignment_slot.page.visit.as_mut() {
            if let Some(s) = rows
                .iter()
                .find(|s| s.target.thread() == v.thread)
                .or_else(|| {
                    (!v.require_origin)
                        .then(|| items.iter().find(|s| s.target.thread() == v.thread))
                        .flatten()
                })
                && v.live.as_ref().is_none_or(|live| {
                    s.participants
                        .iter()
                        .any(|p| p.active && !p.deleted && p.bot_id == live.bot.id.as_uuid())
                })
            {
                if let Some(live) = v.live.as_mut() {
                    if !matches!(
                        s.status,
                        ReferenceStatus::NeedsYou | ReferenceStatus::Failed
                    ) {
                        live.cards.follow_up = false;
                    }
                    live.view
                        .update(header(s, &live.bot, crate::format::lang()), None);
                    changed = true;
                }
            } else if v.require_origin {
                changed |= self.finish_page_chat(false, false);
            }
        }
        let refresh = self.assignment_slot.page.rows != rows
            && self
                .assignment_slot
                .current
                .as_ref()
                .is_some_and(|p| p.rooms.screen == Some(rooms::Screen::Page));
        self.assignment_slot.page.rows = rows;
        if refresh {
            changed |= self.show_page_threads();
        }
        self.assignment_slot.page.project(true) | changed
    }

    fn start_page_chat(&mut self) -> bool {
        if !self.page_owner_current() {
            return false;
        }
        let page = &self.assignment_slot.page;
        let Some(thread) = page.bubble.as_ref().map(|b| b.thread) else {
            return false;
        };
        if !page
            .rows
            .iter()
            .any(|s| s.target.thread() == thread && self.page_present(page.owner.unwrap(), s))
        {
            return false;
        }
        if page.rows.len() > 1 {
            return self.show_page_threads();
        }
        self.begin_page_thread(Some(thread), false, true)
    }

    fn show_page_threads(&mut self) -> bool {
        if self.assignment_slot.page.rows.is_empty() {
            return self.finish_page_chat(false, false);
        }
        if !self.begin_page_thread(None, false, false) {
            return false;
        }
        let lang = crate::format::lang();
        let mut rows = self.assignment_slot.page.rows.iter().collect::<Vec<_>>();
        rows.sort_by_key(|s| {
            std::cmp::Reverse((
                matches!(
                    s.status,
                    ReferenceStatus::NeedsYou | ReferenceStatus::Failed
                ),
                s.updated_at_ms,
            ))
        });
        let entries = rows
            .into_iter()
            .map(|s| {
                let member = s.participants.iter().find(|p| p.active && !p.deleted);
                let mut label =
                    member.map_or_else(|| s.title.clone(), |m| format!("{} · {}", m.name, s.title));
                if matches!(
                    s.status,
                    ReferenceStatus::NeedsYou | ReferenceStatus::Failed
                ) {
                    label = format!("{} · {}", t(lang, Key::AssignmentNeedsYou), label);
                }
                rooms::Entry {
                    id: s.target.thread().as_uuid(),
                    label,
                    avatar: member.and_then(|p| p.avatar),
                }
            })
            .collect();
        let p = self.assignment_slot.current.as_mut().unwrap();
        p.rooms.show_page(entries);
        p.update_room_controls();
        true
    }

    pub(super) fn pick_page_thread(&mut self, thread: ChatId) -> bool {
        let page = &self.assignment_slot.page;
        self.page_owner_current()
            && page
                .rows
                .iter()
                .any(|s| s.target.thread() == thread && self.page_present(page.owner.unwrap(), s))
            && self.begin_page_thread(Some(thread), false, true)
    }

    pub(super) fn focus_page_chat(&mut self) {
        self.focus_page(Focus::Chat);
    }
    pub(super) fn page_follow_up(&mut self) {
        if let Some(live) = self
            .assignment_slot
            .page
            .visit
            .as_mut()
            .and_then(|v| v.live.as_mut())
        {
            live.cards.seen = live.cards.next;
            live.cards.follow_up = live.cards.next.is_none()
                && self
                    .assignment_slot
                    .current
                    .as_ref()
                    .and_then(|p| p.summary())
                    .is_some_and(|s| {
                        matches!(
                            s.status,
                            ReferenceStatus::NeedsYou | ReferenceStatus::Failed
                        )
                    });
            live.view.return_to_chat();
            live.view.focus_composer();
        }
    }

    pub(super) fn begin_page_thread(
        &mut self,
        thread: Option<ChatId>,
        workspace_owned: bool,
        require_origin: bool,
    ) -> bool {
        if !crate::bots::shown() {
            return false;
        }
        let tab = self.tabs().active_tab();
        let document = tab.edits().or_else(|| tab.view.tasks()?.page_document());
        let workspace = if workspace_owned {
            self.current_workspace()
        } else {
            tab.home_workspace()
                .or_else(|| {
                    self.assignment_slot
                        .page
                        .owner
                        .filter(|o| {
                            o.tab == tab.id
                                && o.document == document
                                && self
                                    .assignment_slot
                                    .current
                                    .as_ref()
                                    .is_none_or(|p| !p.workspace_owned)
                        })
                        .map(|o| WorkspaceId::from_uuid(o.scope.workspace.as_uuid()))
                })
                .or_else(|| self.current_workspace())
        };
        let Some(scope) = workspace.and_then(|w| self.bots_scope(w)) else {
            return false;
        };
        let owner = Owner {
            tab: tab.id,
            scope,
            document,
        };
        if thread.is_some()
            && self.assignment_slot.page.owner == Some(owner)
            && self
                .assignment_slot
                .current
                .as_ref()
                .is_some_and(|p| p.thread == thread && p.error.is_none())
        {
            self.show_assignment_thread();
            if let Some(live) = self
                .assignment_slot
                .page
                .visit
                .as_mut()
                .and_then(|v| v.live.as_mut())
            {
                live.cards.seen = None;
                live.cards.follow_up = false;
            }
            self.focus_page_chat();
            if let Some(p) = self.assignment_slot.current.as_mut() {
                p.header.focus = None;
                p.follow_up = false;
                p.workspace_owned = workspace_owned;
                if !p.rooms.busy() && p.rooms.overlay() {
                    self.run_room_control(super::header::Control::Back);
                }
            }
            return true;
        }
        self.finish_page_chat(false, false);
        if self.assignment_slot.page.owner != Some(owner) {
            *self.assignment_slot.page = Page {
                owner: Some(owner),
                ..Default::default()
            };
        }
        let opening = Uuid::new_v4();
        let page = &mut self.assignment_slot.page;
        let require_origin = require_origin
            || (!workspace_owned && page.rows.iter().any(|r| Some(r.target.thread()) == thread));
        page.visit = thread.map(|thread| Visit {
            thread,
            opening,
            require_origin,
            live: None,
        });
        page.bounds = None;
        page.project(true);
        self.assignment_slot.current = Some(Box::new(Details {
            tab: owner.tab,
            workspace,
            workspace_owned,
            nonce: opening,
            thread,
            follow_up: false,
            find_on_open: false,
            rooms: Default::default(),
            job: thread.and_then(resolve),
            error: None,
            session: None,
            list: None,
            header: Default::default(),
        }));
        self.focus_page_chat();
        tracing::debug!(target:"koru_bots::page",?thread,"opening");
        true
    }

    pub(super) fn install_page_chat(&mut self, data: Resolved) -> bool {
        if !self.page_owner_current() {
            return false;
        }
        let page = &self.assignment_slot.page;
        let Some(v) = page.visit.as_ref() else {
            return false;
        };
        let thread = v.thread;
        let owner = page.owner.unwrap();
        if v.live.is_some() || data.summary.target != (ReferenceTarget::Conversation { thread }) {
            return false;
        }
        if v.require_origin && !self.page_present(owner, &data.summary) {
            return self.finish_page_chat(false, false);
        }
        let Some(p) = self
            .assignment_slot
            .current
            .as_mut()
            .filter(|p| p.thread == Some(thread))
        else {
            return false;
        };
        p.rooms.room = data.room;
        p.rooms.revision = data.revision;
        p.header.invalidate();
        let find = std::mem::take(&mut p.find_on_open);
        let Some(bot) = data.bot else {
            p.rooms.held = data.held;
            p.rooms.summary = Some(data.summary);
            p.rooms.fetch_history(thread);
            return true;
        };
        if !data
            .summary
            .participants
            .iter()
            .any(|p| p.active && !p.deleted && p.bot_id == bot.id.as_uuid())
        {
            p.error = Some(Key::AssignUnavailable);
            return true;
        }
        let in_tab = p.workspace_owned && p.rooms.room.is_some();
        if self.panes.iter_groups().any(|(_,g)|matches!(&g.active_tab().view,TabView::Bot(v) if v.chat_id()==thread && v.bot()==Some(bot.id))){
            self.finish_page_chat(false,false);
            self.open_bot_conversation(bot,thread);
            if find && let TabView::Bot(view) = self.active_view() {
                view.find_in_chat();
            }
            return true;
        }
        let owned = OwnedConversation {
            chat: thread,
            destination: bot.home,
            provider: bot.provider.clone(),
            offers: crate::bots::view::BOT_OFFERS,
            refusals: crate::bots::view::BOT_REFUSALS,
        };
        let (mut chat, borrowed) =
            self.borrow_assignment_chat(owned, &bot, &data.names, data.accounts);
        chat.set_context_workspace(Some(owner.scope.workspace));
        chat.focus_assignment_composer();
        chat.set_reduced_motion(self.reduced_motion);
        chat.activate();
        if find {
            chat.open_find();
        }
        if in_tab {
            // Use the same editor transfer as Open in main window. A parked
            // draft or a background tab already owns this room's composer.
            self.finish_page_chat(false, false);
            self.return_assignment_chat(thread, chat, borrowed, bot, true);
            return true;
        }
        let mut view = Box::new(SmallChatView::new(
            header(&data.summary, &bot, crate::format::lang()),
            chat,
            owner.scope,
            self.queue.sessions.clone(),
        ));
        view.visibility(Some(owner.scope), true);
        view.set_window_focused(self.window_focused);
        self.assignment_slot.page.bounds = None;
        let p = self.assignment_slot.current.as_mut().unwrap();
        let follow_up = p.follow_up
            && matches!(
                data.summary.status,
                ReferenceStatus::NeedsYou | ReferenceStatus::Failed
            );
        p.session = Some(Session {
            bot: bot.clone(),
            summary: data.summary,
        });
        let v = self.assignment_slot.page.visit.as_mut().unwrap();
        v.live = Some(Live {
            view,
            bot,
            borrowed,
            cards: Cards {
                listener: Listener::listen(owner.scope, Interest::List),
                follow_up,
                ..Default::default()
            },
        });
        true
    }

    pub(crate) fn finish_page_chat(&mut self, promote: bool, restore: bool) -> bool {
        let current = self.assignment_slot.current.take();
        let p = &mut self.assignment_slot.page;
        let Some(visit) = p.visit.take() else {
            if current.is_some() {
                p.bounds = None;
                p.focus = None;
            }
            return current.is_some();
        };
        let thread = visit.thread;
        p.bounds = None;
        p.focus = None;
        p.pressed = false;
        p.project(true);
        if let Some(Live {
            view,
            bot,
            borrowed,
            ..
        }) = visit.live
        {
            let mut chat = view.into_chat();
            if self
                .dictation
                .as_ref()
                .is_some_and(|live| live.page == Some(visit.opening))
            {
                self.dictation = None;
                koru_ui::dictation::ComposeInto::Held(chat.dictation_composer()).cancel();
            }
            chat.show_dictation(None, Instant::now());
            chat.clear_dictation_send();
            self.return_assignment_chat(thread, chat, borrowed, bot, promote);
        }
        if restore && self.page_owner_current() {
            self.ai_focused = false;
            self.assignment_slot.gallery.split_focus = self
                .assignment_halves()
                .iter()
                .find(|s| s.thread == thread.as_uuid())
                .map(|s| self.half_id(s, false));
            if self.assignment_slot.gallery.split_focus.is_none()
                && self.assignment_slot.page.bubble.is_some()
            {
                self.focus_page(Focus::Bubble);
            }
        }
        tracing::debug!(target:"koru_bots::page",thread=%thread.as_uuid(),promote,"closed");
        true
    }

    fn page_requests(&mut self) -> bool {
        let mut changed = false;
        while let Some(request) = self
            .assignment_slot
            .page
            .live_mut()
            .and_then(SmallChatView::take_request)
        {
            match request {
                Request::Header(Control::Open) => return self.finish_page_chat(true, false),
                Request::Header(Control::Close | Control::Back) => {
                    return self.finish_page_chat(false, true);
                }
                Request::Header(Control::Output) => {
                    let page = &self.assignment_slot.page;
                    if let (Some(v), Some(layout)) = (&page.visit, page.bounds) {
                        let thread = v.thread.as_uuid();
                        if self
                            .assignment_summary(thread)
                            .is_some_and(|s| s.artifact_count > 1)
                        {
                            changed |= self.request_artifact(thread, layout.chat);
                        } else {
                            changed |= self.open_assignment_artifact(thread);
                        }
                    }
                }
                Request::Chat(request) => changed |= self.handle_chat_request(request),
                Request::Queue(crate::bots::queue::Target::Document(id)) => {
                    return self.open_document_target(
                        DocumentTarget {
                            document: DocumentId::from_uuid(id),
                            node: None,
                        },
                        OpenWhere::NewTab,
                    );
                }
                Request::Header(
                    Control::ShowRail
                    | Control::Float
                    | Control::Threads
                    | Control::Context
                    | Control::Pin,
                )
                | Request::Queue(_) => {}
            }
        }
        changed
    }

    pub(crate) fn page_deadline(&self) -> Option<Instant> {
        if self.assignment_slot.pending()
            || self
                .assignment_slot
                .page
                .visit
                .as_ref()
                .and_then(|v| v.live.as_ref())
                .is_some_and(|l| l.cards.more.is_some())
        {
            return Some(Instant::now() + Duration::from_millis(40));
        }
        self.assignment_slot.page.live()?.maintenance_deadline()
    }

    pub(crate) fn maintain_page_chat(&mut self, ws: &mut WorkspaceDoc, now: Instant) -> bool {
        let mut changed = self.maintain_assignment_chat();
        let covered = self.assignment_slot.covers_chat();
        let page = &mut self.assignment_slot.page;
        changed |= page.project(false);
        let Some(v) = page.visit.as_mut() else {
            return changed;
        };
        if let Some(live) = v.live.as_mut() {
            live.view.set_window_focused(self.window_focused);
            changed |= live.view.maintain(ws, now);
            changed |= live.cards.maintain(v.thread, &mut live.view, covered);
            changed |= self.page_requests();
        }
        changed
    }
}
