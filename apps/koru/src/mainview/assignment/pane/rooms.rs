// SPDX-License-Identifier: MPL-2.0

//! Owner-authorized Room navigation and actions. Every receiver belongs to
//! exactly one pane. Switching tabs or leaving a picker drops its replies.
use super::header::Control;
use super::*;
use koru_ai_core::bots::{
    BotTrashedChatCursor,
    references::{ReferenceParticipant, RoomInfo, RoomThread},
};
use koru_api_client::bot_threads::Message;
use koru_i18n::{Lang, t};

#[cfg(test)]
mod tests;

pub(super) const PAGE: usize = 4;
#[derive(Default)]
pub(super) struct State {
    pub(super) room: Option<RoomInfo>,
    pub(super) held: Option<RoomThread>,
    pub(super) summary: Option<ReferenceSummary>,
    pub(super) revision: u64,
    pub(super) screen: Option<Screen>,
    pub(super) notice: Option<Key>,
    job: Pending<Reply>,
    history: Pending<Transcript>,
    transcript: Transcript,
    index: usize,
    part: usize,
    entries: Vec<Entry>,
    next: Option<Uuid>,
    previous: Vec<Option<Uuid>>,
    offset: usize,
    pub(super) generation: Uuid,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Screen {
    Directory(bool),
    Add,
    Lead,
    Confirm(bool),
}
pub(super) struct Entry {
    pub(super) id: Uuid,
    pub(super) label: String,
    pub(super) avatar: Option<u8>,
}
enum Reply {
    List(Vec<Entry>, Option<Uuid>),
    Changed,
    Purged,
    Refresh,
}
#[derive(Default)]
struct Transcript {
    rows: Vec<Message>,
    before: Option<u64>,
}

pub(super) fn participant_label(p: &ReferenceParticipant, lang: Lang) -> String {
    if p.deleted {
        t(lang, Key::RoomChatRemoved).replace("{name}", &p.name)
    } else if !p.active {
        format!("{} · {}", p.name, t(lang, Key::RoomPaneHeld))
    } else {
        p.name.clone()
    }
}

impl State {
    pub(super) fn pending(&self) -> bool {
        self.job.is_some() || self.history.is_some()
    }
    pub(super) fn overlay(&self) -> bool {
        self.screen.is_some() || self.job.is_some()
    }
    pub(super) fn active(&self) -> bool {
        self.held.as_ref().is_none_or(|r| r.lifecycle == "active")
    }
    pub(super) fn trashed(&self) -> bool {
        self.held.as_ref().is_some_and(|r| r.lifecycle == "trashed")
    }
    pub(super) fn members(&self) -> usize {
        self.room
            .as_ref()
            .map_or(1, |r| r.participants.iter().filter(|p| !p.deleted).count())
    }
    pub(super) fn entry(&self, i: usize) -> Option<&Entry> {
        self.entries.get(self.offset + i)
    }
    pub(super) fn heading(&self) -> Key {
        match self.screen {
            Some(Screen::Directory(false)) => Key::RoomPaneRooms,
            Some(Screen::Directory(true)) => Key::WorkspacesTrash,
            Some(Screen::Add) => Key::RoomPaneAdd,
            Some(Screen::Lead) => Key::RoomPaneChoose,
            Some(Screen::Confirm(true)) => Key::RoomPaneConfirm,
            Some(Screen::Confirm(false)) => Key::RoomPaneTrash,
            None => Key::RoomPaneHistory,
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.job.is_some()
    }
    fn clear(&mut self) {
        self.screen = None;
        self.job = None;
        self.entries.clear();
        self.offset = 0;
        self.next = None;
        self.previous.clear();
        self.notice = None;
        self.generation = Uuid::new_v4();
    }
    fn directory(&mut self, workspace: Uuid, trash: bool, after: Option<Uuid>) {
        self.screen = Some(Screen::Directory(trash));
        self.entries.clear();
        self.notice = None;
        self.job = background(move |client| {
            let (items, next) = if trash {
                let BotResponse::TrashedChats { page } = client
                    .ai()
                    .bots(&BotCommand::ListTrashedBotChats {
                        workspace: koru_ai_core::WorkspaceId::from_uuid(workspace),
                        cursor: after.map(|id| BotTrashedChatCursor {
                            chat_id: ChatId::from_uuid(id),
                        }),
                        limit: PAGE as u16,
                    })
                    .map_err(|e| work::failure(&e.code))?
                else {
                    return Err(Key::AssignUnavailable);
                };
                (page.rooms, page.next_cursor.map(|c| c.chat_id.as_uuid()))
            } else {
                let Response::WorkspaceRooms { items, next } = client
                    .ai()
                    .bot_thread(&Command::WorkspaceRooms {
                        workspace,
                        after,
                        limit: PAGE as u16,
                    })
                    .map_err(|e| work::failure(&e.code))?
                else {
                    return Err(Key::AssignUnavailable);
                };
                (items, next)
            };
            if next.is_some() && next <= after {
                return Err(Key::AssignUnavailable);
            }
            Ok(Reply::List(
                items
                    .into_iter()
                    .filter(|r| r.room.workspace_id == workspace)
                    .map(|r| {
                        let name = r.room.participants.first();
                        let label = if r.title.trim().is_empty() {
                            name.map(|p| p.name.clone()).unwrap_or_default()
                        } else {
                            r.title
                        };
                        Entry {
                            id: r.thread,
                            label,
                            avatar: name.and_then(|p| p.avatar),
                        }
                    })
                    .collect(),
                next,
            ))
        });
    }
    fn command(&mut self, command: Command, request: Uuid) {
        self.notice = None;
        self.job = background(move |client| {
            let reply = client
                .ai()
                .bot_thread(&command)
                .map_err(|e| work::failure(&e.code))?;
            match reply {
                Response::Changed { request: id, .. } if id == request => Ok(Reply::Changed),
                Response::RoomPurged { request: id, .. } if id == request => Ok(Reply::Purged),
                Response::RoomChanged { request: id, .. } if id == request => Ok(Reply::Refresh),
                _ => Err(Key::AssignUnavailable),
            }
        });
    }
    pub(super) fn fetch_history(&mut self, thread: ChatId) {
        let before = self.transcript.before;
        self.history = background(move |client| {
            let Response::History {
                messages,
                before: cursor,
                ..
            } = client
                .ai()
                .bot_thread(&Command::History { thread, before })
                .map_err(|e| work::failure(&e.code))?
            else {
                return Err(Key::AssignUnavailable);
            };
            if before.is_some() && cursor >= before {
                return Err(Key::AssignUnavailable);
            }
            let rows = messages
                .into_iter()
                .filter(|m| {
                    m.kind == "words" && m.sender != "engine" && !m.content.body.trim().is_empty()
                })
                .collect();
            Ok(Transcript {
                rows,
                before: cursor,
            })
        });
    }
    pub(super) fn message(&self, lang: Lang) -> Option<(String, &str)> {
        let m = self.transcript.rows.get(self.index)?;
        let name = match &m.sender_info {
            Some(p) => participant_label(p, lang),
            None if m.sender.starts_with("person:") => t(lang, Key::BotsTabYou).to_owned(),
            None => t(lang, Key::BotsDeletedBot).to_owned(),
        };
        Some((name, fragment(&m.content.body, self.part)?))
    }
    pub(super) fn pagination(&self) -> (bool, bool) {
        if matches!(self.screen, Some(Screen::Directory(_))) {
            return (self.previous.len() > 1, self.next.is_some());
        }
        if self.screen.is_some() {
            return (self.offset > 0, self.entries.len() > self.offset + PAGE);
        }
        let older = self.part > 0 || self.index > 0 || self.transcript.before.is_some();
        let newer = self
            .transcript
            .rows
            .get(self.index)
            .is_some_and(|m| fragment(&m.content.body, self.part + 1).is_some())
            || self.index + 1 < self.transcript.rows.len();
        (older, newer)
    }
    fn navigate(&mut self, forward: bool, workspace: Uuid, thread: Option<ChatId>) {
        if let Some(Screen::Directory(trash)) = self.screen {
            if forward {
                self.previous.push(self.next)
            } else {
                self.previous.pop();
            }
            self.directory(workspace, trash, self.previous.last().copied().flatten());
        } else if self.screen.is_some() {
            self.offset = if forward {
                self.offset + PAGE
            } else {
                self.offset.saturating_sub(PAGE)
            };
        } else if forward {
            if self
                .transcript
                .rows
                .get(self.index)
                .is_some_and(|m| fragment(&m.content.body, self.part + 1).is_some())
            {
                self.part += 1
            } else {
                self.index += 1;
                self.part = 0
            }
        } else if self.part > 0 {
            self.part -= 1
        } else if self.index > 0 {
            self.index -= 1;
            self.part = 0
        } else if let Some(thread) = thread {
            self.fetch_history(thread)
        }
    }
}

// Keep every character reachable, including a long unbroken word. These
// boundaries are independent of the gateway's message paging cursor.
fn fragment(mut body: &str, part: usize) -> Option<&str> {
    for i in 0..=part {
        if body.is_empty() {
            return None;
        }
        let mut lines = 0;
        let end = body
            .char_indices()
            .take(145)
            .enumerate()
            .find(|(n, (_, ch))| {
                if *ch == '\n' {
                    lines += 1
                }
                *n == 144 || lines > 4
            })
            .map_or(body.len(), |(_, (at, _))| at);
        if i == part {
            return Some(&body[..end]);
        }
        body = &body[end..];
    }
    None
}

impl Pane {
    fn metrics_thread(&self, control: Control) -> Option<ChatId> {
        if self.rooms.busy() {
            return None;
        }
        match (control, self.rooms.screen) {
            (Control::Metrics, None) if self.rooms.room.is_some() => self.thread,
            (Control::EntryMetrics(i), Some(Screen::Directory(_))) if i < PAGE => {
                Some(ChatId::from_uuid(self.rooms.entry(i)?.id))
            }
            // Add and Lead entries are Bot IDs, never thread IDs.
            _ => None,
        }
    }

    pub(super) fn home(&self) -> Option<Uuid> {
        self.session
            .as_ref()
            .map(|s| s.bot.home.as_uuid())
            .or_else(|| self.rooms.room.as_ref().map(|r| r.workspace_id))
    }
    pub(super) fn summary(&self) -> Option<&ReferenceSummary> {
        self.session
            .as_ref()
            .map(|s| &s.summary)
            .or(self.rooms.summary.as_ref())
    }
    pub(super) fn people(&self) -> &[ReferenceParticipant] {
        self.rooms
            .room
            .as_ref()
            .map(|r| r.participants.as_slice())
            .or_else(|| self.summary().map(|s| s.participants.as_slice()))
            .unwrap_or_default()
    }
    pub(super) fn names(&self, lang: Lang) -> String {
        let lead = self.rooms.room.as_ref().and_then(|r| r.lead_bot);
        self.people()
            .iter()
            .map(|p| {
                let name = participant_label(p, lang);
                if lead == Some(p.bot_id) {
                    format!("{} · {}", name, t(lang, Key::RoomPaneLead))
                } else {
                    name
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
    fn update_room_controls(&mut self) {
        self.rooms.generation = Uuid::new_v4();
        self.header.focus = None;
        self.header.invalidate();
    }
}
impl MainView {
    pub(crate) fn open_workspace_rooms(&mut self, trash: bool) -> bool {
        let Some(workspace) = self.current_workspace() else {
            return false;
        };
        if !crate::bots::shown() {
            return false;
        }
        self.start_assignment_pane(None, self.tabs().active_tab().id, Some(workspace));
        let p = self.assignment_slot.current.as_mut().unwrap();
        p.rooms.previous.push(None);
        p.rooms.directory(workspace.as_uuid(), trash, None);
        true
    }
    pub(super) fn maintain_room(&mut self) -> bool {
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        let mut changed = false;
        if p.session.is_some() && !p.rooms.overlay() && p.list.is_none() {
            // Freeze this revision while a confirmation is visible.
            if let Some(rev) = self.ai_chat.room_revision() {
                p.rooms.revision = p.rooms.revision.max(rev);
            }
            if self.ai_chat.take_room_changed()
                && let Some(room) = self.ai_chat.room_info()
                && Some(room) != p.rooms.room.as_ref()
            {
                p.rooms.room = Some(room.clone());
                p.rooms.generation = Uuid::new_v4();
                p.header.invalidate();
                changed = true;
            }
        }
        if let Some(reply) = poll(&mut p.rooms.history) {
            match reply {
                Ok(mut page) => {
                    let n = page.rows.len();
                    page.rows.append(&mut p.rooms.transcript.rows);
                    p.rooms.transcript = page;
                    p.rooms.index = n.saturating_sub(1);
                    p.rooms.part = 0;
                }
                Err(key) => p.rooms.notice = Some(key),
            }
            p.update_room_controls();
            changed = true;
        }
        let Some(reply) = poll(&mut p.rooms.job) else {
            return changed;
        };
        p.update_room_controls();
        match reply {
            Err(key) => p.rooms.notice = Some(key),
            Ok(Reply::List(items, next)) => {
                p.rooms.entries = items;
                p.rooms.next = next;
            }
            Ok(Reply::Changed) if p.session.is_some() => {
                p.rooms.clear();
                self.ai_chat.refresh_room();
            }
            Ok(Reply::Purged) => {
                if let Some(thread) = p.thread {
                    self.assignment_slot.drafts.remove(&thread);
                }
                return self.open_workspace_rooms(true);
            }
            Ok(Reply::Refresh | Reply::Changed) => {
                let Some(thread) = p.thread else { return false };
                self.close_assignment_pane();
                return self.open_assignment_pane(thread);
            }
        }
        true
    }
    pub(super) fn run_room_control(&mut self, c: Control) -> bool {
        use Control::*;
        if matches!(c, Metrics | EntryMetrics(_)) {
            let Some(p) = self.assignment_slot.current.as_ref() else {
                return false;
            };
            if p.tab != self.tabs().active_tab().id || p.workspace != self.current_workspace() {
                return false;
            }
            let Some(thread) = p.metrics_thread(c) else {
                return false;
            };
            // Return a borrowed conversation and park unsent drafts before
            // moving focus to the Metrics tab.
            self.close_assignment_pane();
            return self.open_metrics(koru_ai_core::bots::MetricsScope::Thread(thread));
        }
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        if p.rooms.busy() {
            return false;
        }
        let Some(workspace) = p.home().or_else(|| p.workspace.map(|id| id.as_uuid())) else {
            return false;
        };
        let r = &mut p.rooms;
        let id = Uuid::new_v4();
        match c {
            Back => {
                r.clear();
            }
            Directory => return self.open_workspace_rooms(false),
            TrashDirectory => return self.open_workspace_rooms(true),
            Previous | Next => {
                let (prev, next) = r.pagination();
                if (c == Previous && !prev) || (c == Next && !next) || r.pending() {
                    return false;
                }
                r.navigate(c == Next, workspace, p.thread)
            }
            Add => {
                if !r.active() || r.members() >= 8 {
                    return false;
                }
                r.clear();
                r.screen = Some(Screen::Add);
                let known = r
                    .room
                    .as_ref()
                    .map(|room| {
                        room.participants
                            .iter()
                            .map(|p| p.bot_id)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_else(|| p.session.iter().map(|s| s.bot.id.as_uuid()).collect());
                r.job = background(move |client| {
                    Ok(Reply::List(
                        work::bots(client, workspace)?
                            .into_iter()
                            .filter(|bot| !known.contains(&bot.id.as_uuid()))
                            .map(|bot| Entry {
                                id: bot.id.as_uuid(),
                                label: bot.name,
                                avatar: Some(bot.avatar),
                            })
                            .collect(),
                        None,
                    ))
                });
            }
            Lead => {
                if !r.active() || r.room.is_none() {
                    return false;
                }
                r.clear();
                r.screen = Some(Screen::Lead);
                r.entries = r
                    .room
                    .as_ref()
                    .unwrap()
                    .participants
                    .iter()
                    .filter(|p| p.active)
                    .map(|p| Entry {
                        id: p.bot_id,
                        label: p.name.clone(),
                        avatar: p.avatar,
                    })
                    .collect();
            }
            Trash | Delete => {
                if r.room.is_none() || r.trashed() != (c == Delete) {
                    return false;
                }
                r.clear();
                r.screen = Some(Screen::Confirm(c == Delete));
            }
            Confirm | Restore => {
                let Some(thread) = p.thread else { return false };
                let revision = r.revision;
                let command = match (c, r.screen) {
                    (Confirm, Some(Screen::Confirm(true))) if r.trashed() => {
                        let Some(source) = r.held.as_ref().and_then(|room| room.held_by) else {
                            return false;
                        };
                        Command::PurgeRoom {
                            id,
                            thread,
                            revision,
                            source,
                        }
                    }
                    (Confirm, Some(Screen::Confirm(false))) if !r.trashed() => Command::TrashRoom {
                        id,
                        thread,
                        revision,
                    },
                    (Restore, None) => {
                        let Some(source) = r.held.as_ref().and_then(|room| room.held_by) else {
                            return false;
                        };
                        Command::RestoreRoom {
                            id,
                            thread,
                            revision,
                            source,
                        }
                    }
                    _ => return false,
                };
                r.command(command, id);
            }
            Pick(i) => {
                let Some(target) = r.entry(i).map(|e| e.id) else {
                    return false;
                };
                if matches!(r.screen, Some(Screen::Directory(_))) {
                    return self.open_assignment_pane(ChatId::from_uuid(target));
                }
                let Some(thread) = p.thread else { return false };
                let bot = BotId::from_uuid(target);
                let command = match r.screen {
                    Some(Screen::Add) => Command::AddParticipant { id, thread, bot },
                    Some(Screen::Lead) => Command::SetRoomLead { id, thread, bot },
                    _ => return false,
                };
                r.command(command, id);
            }
            _ => return false,
        }
        p.list = None;
        p.update_room_controls();
        true
    }
}
