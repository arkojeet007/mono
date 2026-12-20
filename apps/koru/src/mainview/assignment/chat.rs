// SPDX-License-Identifier: MPL-2.0

//! Authorization, live tab loans and the page chat's contextual controls.
//! The AI panel stays bound to its own reader and composer.

mod accessibility;
mod artifacts;
mod header;
mod page;
mod rooms;

use super::{MainView, Pending, background, poll, work};
use crate::{
    ai_chat_view::AiChatView,
    bots::roster::RosterBot,
    mainview::{OpenWhere, TabView},
};
use koru_ai_core::{
    ChatId,
    bots::{
        BotCommand, BotId, BotLifecycle, BotResponse,
        references::{ReferenceStatus, ReferenceSummary, ReferenceTarget},
    },
};
use koru_ai_ui::{ChatSurface, OwnedConversation};
use koru_api_client::bot_threads::{Command, Response};

#[cfg(test)]
use koru_app_shell::panel::Panel;
use koru_core::{DocumentId, NodeId, WorkspaceId};
use koru_editor::trigger::DocumentTarget;
use koru_i18n::Key;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Default)]
pub(crate) struct Slot {
    current: Option<Box<Details>>,
    page: Box<page::Page>,
    gallery: artifacts::Gallery,
    // Only unsent work survives closure. Parked surfaces have no reader.
    drafts: HashMap<ChatId, Box<ChatSurface>>,
}

struct Details {
    follow_up: bool,
    find_on_open: bool,
    tab: u64,
    workspace: Option<WorkspaceId>,
    nonce: Uuid,
    thread: Option<ChatId>,
    rooms: rooms::State,
    job: Pending<Resolved>,
    error: Option<Key>,
    session: Option<Session>,
    list: Option<Box<artifacts::List>>,
    // The app Trash entry point and a Chat list selection follow the
    // workspace. Pill visits follow their source tab, including pinned tabs.
    workspace_owned: bool,
    header: header::Header,
}

struct Resolved {
    names: HashMap<Uuid, String>,
    bot: Option<RosterBot>,
    room: Option<koru_ai_core::bots::references::RoomInfo>,
    held: Option<koru_ai_core::bots::references::RoomThread>,
    revision: u64,
    summary: ReferenceSummary,
    accounts: Vec<koru_ai_ui::AgentAccountsView>,
}

struct Session {
    bot: RosterBot,
    summary: ReferenceSummary,
}

impl Slot {
    pub(crate) fn has_draft(&self, thread: ChatId) -> bool {
        self.drafts.contains_key(&thread)
    }
    pub(crate) fn take_draft(&mut self, thread: ChatId) -> Option<Box<ChatSurface>> {
        self.drafts.remove(&thread)
    }
    pub(crate) fn open(&self) -> bool {
        self.current.is_some()
    }
    pub(crate) fn mounted(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|pane| pane.session.is_some())
    }
    pub(crate) fn pending(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|pane| pane.job.is_some() || pane.rooms.pending())
            || self.artifact_pending()
    }
    fn covers_chat(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|p| p.session.is_none() || p.list.is_some() || p.rooms.overlay())
    }
    /// Keep the selected room in Only unread while its authorized summary loads.
    pub(crate) fn opening_thread(&self) -> Option<ChatId> {
        self.current.as_ref()?.thread
    }

    pub(crate) fn thread(&self) -> Option<Uuid> {
        self.current
            .as_ref()
            .filter(|pane| pane.summary().is_some())
            .and_then(|p| p.thread.map(|t| t.as_uuid()))
    }
}

fn resolve(thread: ChatId) -> Pending<Resolved> {
    background(move |client| {
        let target = ReferenceTarget::Conversation { thread };
        let Response::ReferenceSummaries { items, .. } = client
            .ai()
            .bot_thread(&Command::ReferenceSummaries {
                include_global: false,
                workspace: None,
                targets: vec![target.clone()],
            })
            .map_err(|e| work::failure(&e.code))?
        else {
            return Err(Key::AssignUnavailable);
        };
        let summary = items
            .into_iter()
            .find(|s| s.target == target)
            .ok_or(Key::AssignUnavailable)?;
        let snapshot = match client
            .ai()
            .bot_thread(&Command::Read { thread })
            .map_err(|e| work::failure(&e.code))?
        {
            Response::Read { snapshot } if snapshot.conversation.chat.id == thread => snapshot,
            Response::Room { room } if room.thread == thread.as_uuid() => {
                return Ok(Resolved {
                    bot: None,
                    names: Default::default(),
                    accounts: vec![],
                    revision: room.revision,
                    room: Some(room.room.clone()),
                    held: Some(room),
                    summary,
                });
            }
            _ => return Err(Key::AssignUnavailable),
        };
        let bot_id = snapshot.conversation.label.bot_id;
        let BotResponse::Bot { bot } = client
            .ai()
            .bots(&BotCommand::Read { bot_id })
            .map_err(|e| work::failure(&e.code))?
        else {
            return Err(Key::AssignUnavailable);
        };
        if bot.id != bot_id || bot.lifecycle == BotLifecycle::Trashed {
            return Err(Key::AssignUnavailable);
        }
        // Reading the local account registry can touch disk.
        let accounts =
            crate::agent_accounts::bot_chat_views(&bot_id.as_uuid().hyphenated().to_string());
        Ok(Resolved {
            names: work::bots(client, bot.home_workspace.as_uuid())
                .unwrap_or_default()
                .into_iter()
                .map(|b| (b.id.as_uuid(), b.name))
                .collect(),
            bot: Some(bot.into()),
            room: snapshot.room,
            held: None,
            revision: snapshot.revision,
            summary,
            accounts,
        })
    })
}

impl MainView {
    pub(crate) fn page_thread_follow_up(&mut self, thread: ChatId) -> bool {
        if !self.open_assignment_chat(thread) {
            return false;
        }
        self.show_assignment_thread();
        if let Some(p) = self.assignment_slot.current.as_mut() {
            p.follow_up = true;
        }
        self.page_follow_up();
        true
    }

    pub(crate) fn open_assignment_chat(&mut self, thread: ChatId) -> bool {
        self.begin_page_thread(Some(thread), false, false)
    }

    pub(crate) fn open_workspace_room(&mut self, thread: ChatId) -> bool {
        if self.page_showing(thread) {
            return self.finish_page_chat(true, false);
        }
        self.begin_page_thread(Some(thread), true, false)
    }

    pub(crate) fn room_can_find(&self, chat: ChatId, visit: Option<Uuid>) -> bool {
        if let Some(nonce) = visit {
            self.assignment_slot.current.as_ref().is_some_and(|p| {
                p.nonce == nonce
                    && p.thread == Some(chat)
                    && p.rooms.room.is_some()
                    && p.session.is_some()
                    && p.list.is_none()
                    && !p.rooms.overlay()
                    && self
                        .page_surface()
                        .is_some_and(|s| s.current_chat_id() == Some(chat))
            })
        } else {
            self.explore.bots().visible_room(chat)
        }
    }

    pub(crate) fn find_room(&mut self, chat: ChatId, visit: Option<Uuid>) -> bool {
        if !self.room_can_find(chat, visit) {
            return false;
        }
        if visit.is_none() {
            if !self.open_workspace_room(chat) {
                return false;
            }
            if !self.assignment_slot.open() {
                return match self.active_view() {
                    TabView::Bot(view) if view.chat_id() == chat => view.find_in_chat(),
                    _ => false,
                };
            }
        }
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        if p.thread != Some(chat) {
            return false;
        }
        if p.session.is_none() {
            p.find_on_open = p.job.is_some();
            return p.find_on_open;
        }
        p.header.focus = None;
        self.focus_page_chat();
        self.page_surface_mut()
            .is_some_and(|s| s.current_chat_id() == Some(chat) && s.open_find())
    }

    pub(crate) fn maintain_assignment_chat(&mut self) -> bool {
        if self.dismiss_stale_page_chat() {
            return true;
        }
        let artifacts_changed = self.maintain_assignment_artifacts() | self.maintain_room();
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return artifacts_changed;
        };
        match poll(&mut p.job) {
            None => artifacts_changed,
            Some(Err(key)) => {
                p.error = Some(match key {
                    Key::AssignDenied => Key::AssignmentPaneDenied,
                    Key::AssignOffline => key,
                    _ => Key::BotsConversationUnavailable,
                });
                p.header.invalidate();
                true
            }
            Some(Ok(data)) => self.install_page_chat(data),
        }
    }

    pub(crate) fn refresh_assignment_chat(&mut self, summaries: &[ReferenceSummary]) -> bool {
        let Some(p) = self.assignment_slot.current.as_mut() else {
            return false;
        };
        let Some(prior) = p.summary() else {
            return false;
        };
        let Some(summary) = summaries.iter().find(|s| s.target == prior.target) else {
            return false;
        };
        if summary == prior {
            return false;
        }
        // A different window can remove or restore the Bot supplying the
        // model/settings. Resolve the new entry point on that transition only.
        if p.rooms.active() && !p.rooms.overlay() && prior.participants != summary.participants {
            let lost_entry = p.session.as_ref().is_some_and(|s| {
                let entry = |participant: &koru_ai_core::bots::references::ReferenceParticipant| {
                    participant.bot_id == s.bot.id.as_uuid() && participant.active
                };
                prior.participants.iter().any(entry) && !summary.participants.iter().any(entry)
            });
            let resumed = p.rooms.held.is_some()
                && !prior.participants.iter().any(|p| p.active)
                && summary.participants.iter().any(|p| p.active);
            if lost_entry || resumed {
                let workspace_owned = p.workspace_owned;
                self.close_assignment_chat();
                return self.begin_page_thread(
                    Some(summary.target.thread()),
                    workspace_owned,
                    false,
                );
            }
        }
        if summary.artifact_count == 0 {
            p.list = None;
            if matches!(
                p.header.focus,
                Some(header::Control::Thread | header::Control::Artifacts)
            ) {
                p.header.focus = None;
            }
        }
        if let Some(session) = &mut p.session {
            session.summary = summary.clone();
        } else {
            p.rooms.summary = Some(summary.clone());
        }
        p.header.invalidate();
        true
    }

    pub(crate) fn close_assignment_chat(&mut self) -> bool {
        self.finish_assignment_chat(false)
    }

    pub(super) fn finish_assignment_chat(&mut self, promote: bool) -> bool {
        self.finish_page_chat(promote, !promote)
    }

    fn borrow_assignment_chat(
        &mut self,
        owned: OwnedConversation,
        bot: &RosterBot,
        names: &HashMap<Uuid, String>,
        accounts: Vec<koru_ai_ui::AgentAccountsView>,
    ) -> (Box<ChatSurface>, Option<u64>) {
        let thread = owned.chat;
        let mut borrowed = None;
        let mut session = None;
        for (_, group) in self.panes.iter_groups_mut() {
            if let Some(tab) = group
                .tabs_mut()
                .iter_mut()
                .find(|tab| tab.view.chat_id() == Some(thread))
                && let TabView::Bot(view) = &mut tab.view
                && view.bot() == Some(bot.id)
                && let Some(chat) = view.conversation_mut()
            {
                let mut replacement = AiChatView::owned(owned.clone()).into_surface();
                chat.swap_surface(&mut replacement);
                session = Some(replacement);
                borrowed = Some(tab.id);
                break;
            }
        }
        let mut session = session
            .or_else(|| self.assignment_slot.drafts.remove(&thread))
            .unwrap_or_else(|| AiChatView::owned(owned.clone()).into_surface());
        session.bind_owned(owned);
        session.set_mention_names(names);
        session.set_agent_accounts(accounts);
        (session, borrowed)
    }

    fn return_assignment_chat(
        &mut self,
        thread: ChatId,
        mut session: Box<ChatSurface>,
        borrowed: Option<u64>,
        bot: RosterBot,
        promote: bool,
    ) {
        let mut returned = false;
        if let Some(id) = borrowed {
            for (_, group) in self.panes.iter_groups_mut() {
                if let Some(tab) = group.tabs_mut().iter_mut().find(|t| t.id == id)
                    && let TabView::Bot(view) = &mut tab.view
                    && view.bot() == Some(bot.id)
                    && view.chat_id() == thread
                    && let Some(chat) = view.conversation_mut()
                {
                    chat.swap_surface(&mut session);
                    returned = true;
                    break;
                }
            }
        }
        if !returned {
            if !promote {
                session.dismiss_assignment_attention();
                session.deactivate();
            }
            if promote || session.has_unsent_draft() {
                self.assignment_slot.drafts.insert(thread, session);
            }
        }
        if promote {
            self.open_bot_conversation(bot, thread);
            // If a second door opened the tab during resolution, keep
            // its own draft intact and stop the parked session's reader.
            if let Some(unclaimed) = self.assignment_slot.drafts.get_mut(&thread) {
                unclaimed.deactivate();
            }
        }
    }

    fn assignment_origin(&self) -> Option<DocumentTarget> {
        let p = self.assignment_slot.current.as_ref()?;
        // A pinned document can live outside the workspace showing in
        // Explore. Only the authorized thread summary names the source.
        // The window workspace guards session changes, not navigation.
        let origin = p.summary()?.origin.as_ref()?;
        if p.home()? != origin.workspace_id {
            return None;
        }
        Some(DocumentTarget {
            document: DocumentId::from_uuid(origin.document_id?),
            node: origin.node_id.map(NodeId::from_uuid),
        })
    }
}

#[cfg(test)]
mod tests;
