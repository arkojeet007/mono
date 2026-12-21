// SPDX-License-Identifier: MPL-2.0

//! **Which chats are working, waiting on the person, or holding something
//! they have not seen** (koru-ai D83) — the window's half of the status a
//! chat tab, a Chats row and the chat itself all wear.
//!
//! A chat surface knows whether its reply runs and whether it stopped to
//! ask; only the window knows **what the person is looking at** — the chat
//! in front in each pane, and the side pane's while it is open. One pass,
//! on the maintenance tick every chat's news already arrives on:
//!
//! 1. chat tabs behind another hear their news (`drain_in_background`), so
//!    a ring stops when its reply ends wherever the tab is;
//! 2. a chat that came into view is **seen**, and so is one that left it;
//!    something that arrived in a chat nobody was looking at makes it
//!    **unread** ([`SeenBook`]);
//! 3. every tab and every Chats row takes its status from
//!    [`ChatStatus::of`].
//!
//! **What is seen is device-local**, by the person's choice: one book per
//! process, kept in the session file's `chat_seen=` line beside the tabs
//! (`Settings::chat_seen`), which an older build ignores.
//!
//! **Frames only while a ring turns.** [`MainView::chat_status_deadline`]
//! asks for one every `status::FRAME` while a working chat's ring is on
//! screen and motion is not reduced, and for a background tab's news only
//! while its reply is on its way; an idle window asks for nothing here.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

use koru_ai_ui::{ChatId, MessageId};
use koru_chats_ui::{ChatStatus, ReplyBook, SeenBook};

use super::TabView;
use super::{MainView, epoch_millis};

/// Assignment activity is supplied by the active surface's status reader.
/// Its parked full tab owns neither a second poll nor an animation clock.
fn parked_assignment(tab: &TabView, active: bool) -> bool {
    matches!(tab, TabView::Bot(view) if view.assignment_hidden(active))
}

/// **The process's book**, and its session line as last rendered. One book,
/// because every window of the process shows the same chats to the same
/// person; the line is kept because the session is captured far oftener
/// than the book moves.
struct Book {
    book: SeenBook,
    replies: ReplyBook,
    reply_line: Option<String>,
    revision: u64,
    seen_revision: u64,
    line: Option<String>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Book) -> R) -> R {
    let mut guard = BOOK.lock().unwrap_or_else(|error| error.into_inner());
    f(guard.get_or_insert_with(|| Book {
        book: SeenBook::default(),
        replies: ReplyBook::default(),
        reply_line: None,
        revision: 0,
        seen_revision: 0,
        line: None,
    }))
}

/// Read or change the book. `f` answers whether it changed it, so the line
/// is rendered again only then.
fn change_book<R>(f: impl FnOnce(&mut SeenBook) -> (R, bool)) -> R {
    with(|book| {
        let (answer, moved) = f(&mut book.book);
        if moved {
            book.line = None;
            book.seen_revision = book.seen_revision.wrapping_add(1);
        }
        answer
    })
}

#[cfg(test)]
fn with_book<R>(f: impl FnOnce(&mut SeenBook) -> R) -> R {
    change_book(|book| (f(book), true))
}

/// Fold in the session file's line. **A merge, never a replace**: a second
/// window restoring the line the first wrote changes nothing, and nothing a
/// window restores can make a chat already seen read as unread again.
pub(super) fn restore(line: &str) {
    if line.is_empty() {
        return;
    }
    let read = SeenBook::parse(line);
    change_book(|book| {
        book.merge(read);
        ((), true)
    });
}

/// The line for the session file — rendered again only after the book
/// moved, because the session is captured on every persist check.
pub(super) fn capture() -> String {
    with(|book| {
        book.line
            .get_or_insert_with(|| book.book.to_storage())
            .clone()
    })
}

/// Merge every window's line into the same per-thread high-water marks.
pub(super) fn restore_replies(line: &str) {
    if line.is_empty() {
        return;
    }
    let incoming = ReplyBook::parse(line);
    with(|book| {
        book.replies.merge(incoming);
        book.reply_line = None;
        book.revision = book.revision.wrapping_add(1);
    });
}

pub(super) fn capture_replies() -> String {
    with(|book| {
        book.reply_line
            .get_or_insert_with(|| book.replies.to_storage())
            .clone()
    })
}

/// A visible reply advances the shared mark. Listing an older thread for
/// the first time initializes its mark without lighting an unread badge.
pub(super) fn reply_unread(thread: ChatId, newest: u64, visible: bool) -> bool {
    with(|book| {
        let changed = if visible {
            book.replies.seen(thread, newest)
        } else {
            book.replies.observe(thread, newest)
        };
        if changed {
            book.reply_line = None;
            book.revision = book.revision.wrapping_add(1);
        }
        book.replies.unread(thread, newest)
    })
}

/// Page bubbles observe this process record without another service watch.
pub(super) fn with_replies<T>(read: impl FnOnce(&ReplyBook, u64) -> T) -> T {
    with(|book| read(&book.replies, book.revision))
}

fn see_reply(thread: ChatId, position: u64) -> bool {
    with(|book| {
        if book.replies.seen(thread, position) {
            book.reply_line = None;
            book.revision = book.revision.wrapping_add(1);
            true
        } else {
            false
        }
    })
}

/// The first sight of an older conversation is a baseline, not a view of
/// its contents. Observe once on page delivery. Paint and future reads
/// can then compare against the process mark without mutating it.
pub(crate) fn thread_unread(row: &koru_ai_core::bots::threads::Row, observe: bool) -> bool {
    let chat = ChatId::from_uuid(row.thread);
    let position = row.newest_reply.map_or(0, |p| p.position);
    if observe {
        reply_unread(chat, position, false)
    } else {
        with(|book| book.replies.unread(chat, position))
    }
}

/// A chat that was deleted keeps no mark.
pub(super) fn forget(chat: ChatId) {
    change_book(|book| ((), book.forget(chat)));
    with(|book| {
        if book.replies.forget(chat) {
            book.reply_line = None;
            book.revision = book.revision.wrapping_add(1);
        }
    });
}

/// What one open chat says, gathered across every surface showing it.
#[derive(Default)]
struct Open {
    working: bool,
    needs_you: bool,
    arrived: bool,
    /// A send was taken or a reply ended: the chat moves up its list.
    moved: bool,
    newest: Option<MessageId>,
}

impl MainView {
    pub(super) fn ambient_frame(&self) -> std::time::Duration {
        if self.window_focused {
            koru_chats_ui::status::FRAME
        } else {
            koru_draw::anim::UNFOCUSED_AMBIENT_FRAME
        }
    }

    /// **The status pass** — see the module docs. `true` when a mark moved
    /// or a ring turned, and a repaint is owed.
    ///
    /// The window calls `maintain_chat_status_detail`, which tells the two
    /// apart; this is the single answer the tests ask for.
    #[cfg(test)]
    pub(super) fn maintain_chat_status(&mut self) -> bool {
        let (structural, frame_tick) = self.maintain_chat_status_detail();
        structural || frame_tick
    }

    /// Detailed status pass separating structural status/unread/order changes
    /// from an ambient spinner cadence tick (`(structural, frame_tick)`).
    pub(super) fn maintain_chat_status_detail(&mut self) -> (bool, bool) {
        let now_ms = epoch_millis();
        let reduced = self.reduced_motion;
        let mut changed = false;

        // 1. Every chat tab but the one the view's own pass maintains hears
        //    its news, and says what it is doing.
        let focused = self.panes.focused_path().clone();
        let mut open: HashMap<ChatId, Open> = HashMap::new();
        let mut looking: HashSet<ChatId> = HashSet::new();
        for (path, group) in self.panes.iter_groups_mut() {
            let active = group.active();
            for (index, tab) in group.tabs_mut().iter_mut().enumerate() {
                let conversation_visible =
                    !matches!(&tab.view, TabView::Bot(view) if !view.conversation_visible());
                let parked = parked_assignment(&tab.view, index == active);
                let Some(view) = tab.view.chat_view_mut() else {
                    continue;
                };
                view.set_window_focused(self.window_focused);
                if parked {
                    changed |= view.drain_queued_updates();
                } else if !(path == focused && index == active) {
                    changed |= view.drain_in_background();
                }
                let Some(chat) = view.chat_id() else {
                    continue;
                };
                if index == active && conversation_visible {
                    looking.insert(chat);
                    if !parked && let Some(position) = view.visible_reply_position(chat) {
                        changed |= see_reply(chat, position);
                    }
                }
                let facts = open.entry(chat).or_default();
                facts.working |= view.is_working();
                facts.needs_you |= view.needs_you();
                let arrived = view.take_arrival();
                facts.arrived |= arrived;
                facts.moved |= view.take_activity();
                facts.newest = facts.newest.or(view.newest_seen_message());
                if arrived && let TabView::Bot(bot) = &mut tab.view {
                    changed |= bot.cloud_chat_arrived();
                }
            }
        }
        // Observe only a published reply actually loaded by the visible
        // page chat. A status refresh can lead the live transcript.
        if let Some((chat, position)) = self.page_visible_reply() {
            changed |= see_reply(chat, position);
        }
        // The side pane: looked at while it is open.
        if let Some(chat) = self.ai_chat.current_chat_id() {
            if self.ai_visible() {
                looking.insert(chat);
                if let Some(position) = self.ai_chat.visible_reply_position(chat) {
                    changed |= see_reply(chat, position);
                }
            }
            let facts = open.entry(chat).or_default();
            facts.working |= self.ai_chat.is_working();
            facts.needs_you |= self.ai_chat.needs_you();
            facts.arrived |= self.ai_chat.take_arrival();
            facts.moved |= self.ai_chat.take_activity();
            facts.newest = facts.newest.or(self.ai_chat.newest_seen_message());
        }
        self.ai_chat.set_reduced_motion(reduced);

        // 2. Looks begun, continued and ended; news nobody was looking at.
        let mut listed: HashMap<ChatId, i64> = self
            .explore
            .chats_mut()
            .chats()
            .iter()
            .map(|chat| (chat.id, chat.updated_at.millis()))
            .collect();
        let was_looking = std::mem::take(&mut self.chats_looking);
        let bot_chats: Vec<_> = self.explore.bots().main_message_metadata().collect();
        listed.extend(bot_chats.iter().map(|(_, chat, at)| (*chat, *at)));
        // Viewing a reply above advances only its visible position. The
        // Room's metadata clock and generic arrival flags also include
        // renames, self-authored messages and requests. Never use those
        // as a reply, or initialize history repeatedly on animation ticks.
        let unread_rooms = rooms(self.explore.bots_mut());
        if open.values().any(|facts| facts.moved) {
            self.explore.bots_mut().owe_activity();
        }
        // A chat that came into view, and where its NEW divider goes: after
        // the message seen last, when something arrived since (D84). Read
        // before the look marks it seen.
        let mut came_into_view: Vec<(ChatId, Option<MessageId>)> = Vec::new();
        let (statuses, unread_bots) = change_book(|book| {
            let mut moved = false;
            // Match Chats' initial baseline: old unmarked history is seen,
            // but subsequent activity in a closed conversation is unread.
            for (_, chat, at) in &bot_chats {
                if book.mark(*chat).is_none() {
                    moved |= book.seen(*chat, *at, None);
                }
            }
            for (chat, facts) in &open {
                if looking.contains(chat) {
                    if !was_looking.contains(chat) {
                        let from = book
                            .is_unread(*chat, listed.get(chat).copied())
                            .then(|| book.last_seen(*chat))
                            .flatten();
                        came_into_view.push((*chat, from));
                        moved |= book.seen(*chat, now_ms, facts.newest);
                    } else if let Some(newest) = facts.newest {
                        moved |= book.saw_message(*chat, newest);
                    }
                } else if facts.arrived {
                    moved |= book.arrived(*chat, now_ms, facts.newest);
                }
            }
            for chat in was_looking.difference(&looking) {
                let newest = open.get(chat).and_then(|facts| facts.newest);
                moved |= book.seen(*chat, now_ms, newest);
            }
            // 3. Every chat's status: what its surfaces say, and unread when
            //    nobody is looking at it and something arrived.
            let unread = |chat: ChatId| {
                !looking.contains(&chat) && book.is_unread(chat, listed.get(&chat).copied())
            };
            let mut statuses: HashMap<ChatId, ChatStatus> = listed
                .keys()
                .map(|chat| (*chat, ChatStatus::of(false, false, unread(*chat))))
                .collect();
            for (chat, facts) in &open {
                statuses.insert(
                    *chat,
                    ChatStatus::of(facts.working, facts.needs_you, unread(*chat)),
                );
            }
            let unread_bots = bot_chats
                .iter()
                // A Bot row uses only its eligible published-main timestamp.
                // Generic chat arrival flags also include requests and cards.
                .filter_map(|(bot, chat, at)| {
                    (!looking.contains(chat)
                        && book.mark(*chat).is_some_and(|mark| *at > mark.at_ms))
                    .then_some(*bot)
                })
                .collect();
            ((statuses, unread_bots), moved)
        });
        changed |= self.explore.bots_mut().set_unread(unread_bots);
        changed |= self
            .explore
            .bots_mut()
            .set_room_status(self.assignment_slot.opening_thread(), unread_rooms);
        self.chats_looking = looking;
        let divider_for = |chat: Option<ChatId>| {
            chat.and_then(|chat| {
                came_into_view
                    .iter()
                    .find(|(seen, _)| *seen == chat)
                    .map(|(_, from)| (chat, *from))
            })
        };

        let mut turning = false;
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.active();
            for (index, tab) in group.tabs_mut().iter_mut().enumerate() {
                let still = reduced || parked_assignment(&tab.view, index == active);
                if let Some(view) = tab.view.chat_view_mut() {
                    // Opened on what is new, or the divider of a look
                    // before put away.
                    if let Some((chat, from)) = divider_for(view.chat_id()) {
                        changed |= view.show_new_from(chat, from);
                    }
                    let status = view
                        .chat_id()
                        .and_then(|chat| statuses.get(&chat).copied())
                        .unwrap_or_default();
                    changed |= view.set_status(status, still);
                    turning |= status.animating(still);
                } else if let super::tab::TabView::Session(sess) = &mut tab.view {
                    changed |= sess.set_reduced_motion(still);
                    turning |= sess.status_animating(still);
                }
            }
        }
        if let Some((chat, from)) = divider_for(self.ai_chat.current_chat_id()) {
            changed |= self.ai_chat.show_new_from(chat, from);
        }
        let rows = self.explore.chats_mut();
        // A chat that moved takes its place at once (D85); the listing the
        // move also asks for is the authority when it comes.
        for (chat, facts) in &open {
            if facts.moved {
                changed |= rows.touch(*chat, now_ms);
            }
        }
        changed |= rows.set_reduced_motion(reduced);
        changed |= rows.set_statuses(statuses);
        if self.explore.showing_chats() {
            turning |= self.explore.chats_mut().animating();
        }
        changed |= self.explore.bots_mut().set_reduced_motion(reduced);
        turning |= self.sidebar.is_open()
            && self.explore.showing_bots()
            && self.explore.bots().animating();
        let frame_due = if turning {
            let now = Instant::now();
            let due = self.chat_status_frame_at.is_none_or(|at| now >= at);
            if due || changed {
                // Share the process-wide cadence grid with `FaceClock` and
                // `ChatSurface::work_tick` so every working animation lands on
                // one GPU frame.
                let next = koru_draw::anim::next_cadence_step(now, self.ambient_frame());
                self.chat_status_frame_at = Some(next);
            }
            due
        } else {
            self.chat_status_frame_at = None;
            false
        };
        (changed, frame_due)
    }

    /// **When the status pass is next owed** — at the status frame while a
    /// ring turns on screen, and at a background chat tab's own poll while
    /// its reply is on its way. `None` for an idle window.
    pub(super) fn chat_status_deadline(&self) -> Option<Instant> {
        let focused = self.panes.focused_path().clone();
        let mut deadline: Option<Instant> = None;
        let mut turning = false;
        for (path, group) in self.panes.iter_groups() {
            let active = group.active();
            for (index, tab) in group.tabs().iter().enumerate() {
                if parked_assignment(&tab.view, index == active) {
                    continue;
                }
                if let super::tab::TabView::Session(sess) = &tab.view {
                    turning |= sess.status_animating(self.reduced_motion);
                    continue;
                }
                let Some(view) = tab.view.chat_view() else {
                    continue;
                };
                turning |= view.status().animating(self.reduced_motion);
                if !(path == focused && index == active)
                    && let Some(at) = view.background_deadline()
                {
                    deadline = Some(deadline.map_or(at, |was| was.min(at)));
                }
            }
        }
        turning |= self.explore.showing_chats() && self.explore.chats_turning();
        turning |= self.sidebar.is_open()
            && self.explore.showing_bots()
            && self.explore.bots().animating();
        if turning {
            let now = Instant::now();
            let step = self.ambient_frame();
            let at = self
                .chat_status_frame_at
                .filter(|at| *at > now && *at <= now + step)
                .unwrap_or_else(|| koru_draw::anim::next_cadence_step(now, step));
            deadline = Some(deadline.map_or(at, |was| was.min(at)));
        }
        deadline
    }
}

#[cfg(test)]
mod tests;

pub(crate) fn read_revision() -> (u64, u64) {
    with(|book| (book.seen_revision, book.revision))
}

/// Observe only on delivery. A proven reply arrival can precede the first
/// visit to a side thread. Initialize the mark before its new reply then.
/// The ordinary first visit still starts with existing replies read.
pub(crate) fn observe_bubble(snapshot: &crate::bots_hub::Snapshot, arrival: Option<(ChatId, u64)>) {
    with(|book| {
        let mut moved = false;
        if let Some((thread, position)) = arrival {
            moved |= book.replies.observe(thread, position.saturating_sub(1));
        }
        for &(id, position) in &snapshot.room_replies {
            moved |= book.replies.observe(id, position);
        }
        if moved {
            book.reply_line = None;
            book.revision = book.revision.wrapping_add(1);
        }
        for bot in &snapshot.bots {
            if book.book.mark(bot.main_chat).is_none() {
                let at = bot
                    .summary
                    .as_ref()
                    .and_then(|s| s.latest.as_ref())
                    .map_or(0, |m| m.at_ms);
                if book.book.seen(bot.main_chat, at, None) {
                    book.line = None;
                    book.seen_revision = book.seen_revision.wrapping_add(1);
                }
            }
        }
    });
}

#[cfg(test)]
fn bubble_unread(snapshot: &crate::bots_hub::Snapshot, arrival: Option<(ChatId, u64)>) -> bool {
    bubble_unread_for(
        snapshot,
        arrival,
        &crate::bots_hub::Groups::SharedExcept(vec![]),
    )
}
pub(crate) fn bubble_unread_for(
    snapshot: &crate::bots_hub::Snapshot,
    arrival: Option<(ChatId, u64)>,
    groups: &crate::bots_hub::Groups,
) -> bool {
    with(|book| {
        arrival.is_some_and(|(thread, position)| book.replies.unread(thread, position))
            || snapshot.room_replies.iter().any(|&(id, position)| {
                groups.includes(Some(id.as_uuid())) && book.replies.unread(id, position)
            })
            || snapshot
                .bots
                .iter()
                .filter(|bot| groups.includes(Some(bot.id.as_uuid())))
                .any(|bot| {
                    bot.summary
                        .as_ref()
                        .and_then(|s| s.latest.as_ref())
                        .is_some_and(|m| {
                            book.book
                                .mark(bot.main_chat)
                                .is_some_and(|seen| seen.at_ms < m.at_ms)
                        })
                })
    })
}

fn rooms(roster: &mut crate::bots::BotsRoster) -> HashSet<ChatId> {
    let (replies, observe) = roster.room_replies();
    with(|book| {
        if observe {
            for &(id, position) in replies {
                if book.replies.observe(id, position) {
                    book.reply_line = None;
                    book.revision = book.revision.wrapping_add(1);
                }
            }
        }
        replies
            .iter()
            .filter_map(|&(id, position)| book.replies.unread(id, position).then_some(id))
            .collect()
    })
}

/// Both windows use the same read positions. Being selected while opening
/// a chat is not evidence that any of its reply has become visible.
pub(super) fn for_peer(
    roster: &mut crate::bots::BotsRoster,
    open: Option<ChatId>,
    visible: Option<&koru_ai_ui::ChatSurface>,
) -> bool {
    let mut changed = false;
    if let Some(chat) = open
        && let Some(position) = visible.and_then(|v| v.visible_reply_position(chat))
    {
        changed |= see_reply(chat, position);
    }
    let unread_rooms = rooms(roster);
    changed |= roster.set_room_status(open, unread_rooms);
    let unread = change_book(|book| {
        let mut moved = false;
        let mut unread = HashSet::new();
        for (id, chat, at) in roster.main_message_metadata() {
            if book.mark(chat).is_none() || visible.is_some_and(|v| v.shown_chat_id() == Some(chat))
            {
                moved |= book.seen(
                    chat,
                    at,
                    visible
                        .filter(|v| v.shown_chat_id() == Some(chat))
                        .and_then(|v| v.newest_seen_message()),
                );
            } else if book.mark(chat).is_some_and(|m| m.at_ms < at) {
                unread.insert(id);
            }
        }
        (unread, moved)
    });
    changed | roster.set_unread(unread)
}
