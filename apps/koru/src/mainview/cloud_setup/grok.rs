// SPDX-License-Identifier: MPL-2.0
//! Prepare only. The owner reads below are observations, never a frozen export.
use super::{Bot, Check, MainView, check_request, request};
use koru_ai_core::bots::BotChatPurpose;
#[cfg(not(test))]
use koru_ai_core::bots::{BotCommand, BotResponse};
use koru_api_client::bot_threads as thread;
use std::sync::mpsc::{self, TryRecvError};
use uuid::Uuid;

type Result<T> = std::result::Result<T, &'static str>;
const CHANGED: &str = "The Bot or workspace changed. Prepare Grok again.";
const UNAVAILABLE: &str = "Could not read the Bot’s conversation and Routines. Try again.";

pub(in crate::mainview) struct Pending {
    tab: u64,
    selected: Box<Bot>,
    profile: Uuid,
    result: mpsc::Receiver<Result<String>>,
}

// Never forward titles, content, page references, account IDs or paths. Use
// the main conversation's effective model, which can override Bot defaults.
fn selector(bot: &Bot, profile: Uuid, s: &thread::Snapshot, routines: usize) -> Result<String> {
    let chat = &s.conversation.chat;
    if s.conversation.label.bot_id != bot.id
        || s.conversation.label.purpose != BotChatPurpose::Main
        || chat.id != bot.main_chat
        || chat.profile_id.map(|id| id.as_uuid()) != Some(profile)
        || chat.id.as_uuid().is_nil()
        || s.paused != bot.paused
        || s.origin.is_some()
        || bot.config.model.provider.as_str() != "agent-grok"
        || routines > 16
    {
        return Err(CHANGED);
    }
    if !s.turns.is_empty() || s.waiting_messages != 0 {
        return Err("Finish the pending conversation before preparing Grok.");
    }
    if chat.current_model.provider.as_str() != "agent-grok" {
        return Err("The main conversation uses a different runtime.");
    }
    let mut effective = bot.clone();
    effective.config.model = chat.current_model.clone();
    let selection = request(&effective)?;
    let check = check_request(&effective, profile, bot.home_workspace.as_uuid())?;
    let scope = check.split('.').nth(1).ok_or(CHANGED)?;
    let encoded = selection.rsplit('.').next().ok_or(CHANGED)?;
    let mut digest = blake3::Hasher::new_derive_key("Koru Grok preparation v1");
    digest.update(check.as_bytes());
    digest.update(chat.id.as_uuid().as_bytes());
    digest.update(&s.settings_revision.to_le_bytes());
    digest.update(&s.head_sequence.to_le_bytes());
    digest.update(&(routines as u64).to_le_bytes());
    Ok(format!(
        "g1.{scope}.grok.{encoded}.{}.{}.{routines}",
        digest.finalize().to_hex(),
        s.head_sequence
    ))
}

#[cfg(not(test))]
fn read(bot: &Bot, profile: Uuid) -> Result<String> {
    let root = crate::search::gateway_root();
    let client = crate::bots::link::connect(root.as_deref()).ok_or(UNAVAILABLE)?;
    let ai = client.ai();
    let conversation = || match ai.bot_thread(&thread::Command::Read {
        thread: bot.main_chat,
    }) {
        Ok(thread::Response::Read { snapshot }) => Ok(snapshot),
        _ => Err(UNAVAILABLE),
    };
    let snapshot = conversation()?;
    let BotResponse::Routines { page } = ai
        .bots(&BotCommand::ReadRoutines {
            bot_id: bot.id,
            after_schedule: None,
            limit: 16,
        })
        .map_err(|_| UNAVAILABLE)?
    else {
        return Err(UNAVAILABLE);
    };
    if page.bot_id != bot.id || page.bot_revision != bot.revision {
        return Err(CHANGED);
    }
    if page.next_schedule.is_some() {
        return Err("Grok preparation supports up to 16 Routines in this preview.");
    }
    let BotResponse::Bot { bot: current } = ai
        .bots(&BotCommand::Read { bot_id: bot.id })
        .map_err(|_| UNAVAILABLE)?
    else {
        return Err(UNAVAILABLE);
    };
    if &current != bot {
        return Err(CHANGED);
    }
    // Thread settings and activity can change without a new Bot revision.
    let first = selector(bot, profile, &snapshot, page.items.len())?;
    let latest = conversation()?;
    if first != selector(bot, profile, &latest, page.items.len())? {
        return Err(CHANGED);
    }
    Ok(first)
}

impl MainView {
    pub(in crate::mainview) fn begin_grok_move(
        &mut self,
        tab: u64,
        selected: Result<(Bot, Uuid)>,
    ) -> bool {
        if self.cloud_check.is_some() {
            return false;
        }
        let (bot, profile) = match selected {
            Ok(v) => v,
            Err(reason) => return self.open_cloud_setup(Err(reason)),
        };
        let (send, result) = mpsc::sync_channel(1);
        #[cfg(not(test))]
        {
            let selected = bot.clone();
            let wake = self.agent.wake_proxy();
            if std::thread::Builder::new()
                .name("grok-prepare".into())
                .spawn(move || {
                    let _ = send.send(read(&selected, profile));
                    if let Some(proxy) = wake {
                        let _ = proxy.send_event(koru_workspace_host::app::Wake::Store);
                    }
                })
                .is_err()
            {
                return self.open_cloud_setup(Err(UNAVAILABLE));
            }
        }
        #[cfg(test)]
        drop(send);
        self.cloud_check = Some(Check::Grok(Pending {
            tab,
            profile,
            selected: Box::new(bot),
            result,
        }));
        self.cloud_stage(super::Stage::Inspect);
        true
    }

    pub(super) fn finish_grok_move(&mut self) -> bool {
        let Some(Check::Grok(p)) = &self.cloud_check else {
            return false;
        };
        let result = match p.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(UNAVAILABLE),
        };
        let Some(Check::Grok(p)) = self.cloud_check.take() else {
            unreachable!()
        };
        let valid = matches!((&self.pane_context,&self.profile_wait.waiting),
            (Some((_,profile,_,Some(workspace))),None) if profile.as_uuid()==p.profile && workspace.as_uuid()==p.selected.home_workspace.as_uuid())
            && self.tabs().active_tab().id == p.tab
            && self
                .asking_bot_tab_mut(p.tab, p.selected.id)
                .and_then(|v| v.cloud_selection())
                == Some(Ok(&*p.selected));
        self.open_cloud_setup(if valid { result } else { Err(CHANGED) })
    }
}
#[cfg(test)]
mod tests;
