// SPDX-License-Identifier: MPL-2.0

//! What the Launcher outside Koru started, turned into what a window here
//! does with it.

use koru_agent_wire::{LauncherIntent, SessionKind};
use koru_workspace_host::{AgentAsk, NavigationTarget};

use super::*;
use crate::agent::Arrival;

/// What the window loop is asked for `intent`. `None` when it names something
/// this build cannot read; then nothing opens and nothing is answered.
pub(crate) fn ask(intent: LauncherIntent, arrival: Arrival) -> Option<AgentAsk> {
    let workspace = WorkspaceId::parse(&intent.place().workspace)?;
    let own_window = intent.own_window();
    let choice = match intent {
        LauncherIntent::OpenDocument { document, .. } => {
            let target = NavigationTarget::Document {
                document: koru_core::DocumentId::parse(&document)?,
                node: None,
            };
            return Some(shown_by_the_shell(target, arrival));
        }
        LauncherIntent::OpenStandaloneTask { document, node, .. } => {
            let target = NavigationTarget::Task {
                document: koru_core::DocumentId::parse(&document)?,
                node: koru_core::NodeId::parse(&node)?,
            };
            return Some(shown_by_the_shell(target, arrival));
        }
        // A window with a New Tab and nothing asked of it.
        LauncherIntent::NewWindow { .. } => {
            arrival.done();
            return Some(AgentAsk::Launch {
                opens_on: Box::new(None::<Seat>),
                own_window: true,
            });
        }
        LauncherIntent::NewBlankDocument { .. } => new(NewItem::Document, None),
        LauncherIntent::NewChat {
            prompt,
            auto_send,
            attached,
            ..
        } if !attached.is_empty() => Choice::ChatWith {
            words: prompt,
            send: auto_send,
            attached,
        },
        LauncherIntent::NewChat {
            prompt: Some(text),
            auto_send: true,
            ..
        } => Choice::Create(Create::Ask { text }),
        LauncherIntent::NewChat { prompt, .. } => new(NewItem::Chat, prompt),
        LauncherIntent::NewTask { .. } => new(NewItem::Task, None),
        LauncherIntent::NewCanvas { .. } => Choice::Command(Command::NewCanvas),
        LauncherIntent::NewBot { .. } => new(NewItem::Bot, None),
        LauncherIntent::OpenBot { bot, .. } => Choice::Bot {
            bot: uuid::Uuid::parse_str(&bot).ok()?,
            workspace: Some(workspace),
        },
        LauncherIntent::OpenSession {
            profile_key: Some(key),
            working_dir,
            ..
        } => Choice::Terminal {
            key,
            folder: working_dir,
        },
        LauncherIntent::OpenSession { session, .. } => new(
            match session {
                SessionKind::Shell => NewItem::Shell,
                SessionKind::Agent => NewItem::AgentTerminal,
            },
            None,
        ),
        LauncherIntent::OpenSettings { page, .. } => Choice::Settings(page),
        LauncherIntent::OpenSocials { .. } => Choice::Command(Command::Socials),
        LauncherIntent::OpenImport { .. } => Choice::Command(Command::Import),
        LauncherIntent::OpenWelcome { .. } => Choice::Command(Command::Welcome),
    };
    let seat = Seat {
        workspace: Some(workspace),
        arrival: Some(arrival),
        ..Seat::on(choice)
    };
    Some(AgentAsk::Launch {
        opens_on: Box::new(Some(seat)),
        own_window,
    })
}

fn new(item: NewItem, words: Option<String>) -> Choice {
    Choice::New { item, words }
}

/// A window of its own for something already stored.
fn shown_by_the_shell(target: NavigationTarget, arrival: Arrival) -> AgentAsk {
    arrival.done();
    AgentAsk::Open(Box::new(PaneRequest::Navigate {
        target,
        match_text: None,
        disposition: SearchTargetDisposition::NewWindow,
    }))
}

impl MainView {
    /// Do what was asked from outside in this window, once it is on the
    /// workspace that was asked for.
    pub(crate) fn take_seat(&mut self, seat: Seat) {
        self.launched.waiting.push(Waiting {
            seat,
            until: Instant::now() + ARRIVE_WITHIN,
        });
    }

    /// `seat` opened what it was for. Words go on being answered for by the
    /// chat that has them; nothing else has any.
    pub(super) fn landed(&mut self, mut arrival: Arrival, in_a_chat: bool) {
        arrival.shown();
        if in_a_chat && let Some(chat) = self.tabs_mut().active_mut().view.chat_view_mut() {
            chat.dictation_surface_mut()
                .keep_until_sent(Box::new(arrival));
        }
    }
}
