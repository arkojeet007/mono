// SPDX-License-Identifier: MPL-2.0
//! Prepare or verify one synthetic reply after explicit confirmation. The owner reads below are observations, never a frozen export.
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

enum Action {
    Prepare,
    Route,
    Ask,
    Confirmed(String),
}

pub(in crate::mainview) struct Pending {
    action: Action,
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

// Restrict the local preview to a single idle test conversation. The
// operator still requires explicit consent and a prepared guest sign-in.
fn route_request(bot: &Bot, selection: &str) -> Result<String> {
    if bot.paused || !selection.ends_with(".0") {
        return Err("Use an active Grok test Bot without Routines.");
    }
    let thread = bot.main_chat.as_uuid().simple();
    Ok(format!(
        "m1.{thread}.{}",
        selection.strip_prefix("g1.").ok_or(CHANGED)?
    ))
}

#[cfg(not(test))]
fn read(bot: &Bot, profile: Uuid, route: bool) -> Result<String> {
    let root = crate::search::gateway_root();
    let client = crate::bots::link::connect(root.as_deref()).ok_or(UNAVAILABLE)?;
    let ai = client.ai();
    let conversation = || match ai.bot_thread(&thread::Command::Read {
        thread: bot.main_chat,
    }) {
        Ok(thread::Response::Read { snapshot }) => Ok(snapshot),
        _ => Err(UNAVAILABLE),
    };
    // A failed session can leave an interrupted turn. Permit return only
    // for an already held route, even if that turn prevents a new move.
    if route {
        let ticket = std::env::current_exe()
            .map_err(|_| UNAVAILABLE)?
            .with_file_name(format!("vm-{}.json", bot.id.as_uuid().simple()));
        if ticket.try_exists().map_err(|_| UNAVAILABLE)? {
            return Ok(format!("r1.{}", bot.id.as_uuid().simple()));
        }
    }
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
    if route
        && (latest.team_paused
            || latest
                .participants
                .iter()
                .any(|p| p.bot != bot.id.as_uuid()))
    {
        return Err("Choose an active Grok test Bot in a one-on-one conversation.");
    }
    if first != selector(bot, profile, &latest, page.items.len())? {
        return Err(CHANGED);
    }
    if route {
        route_request(bot, &first)
    } else {
        Ok(first)
    }
}

impl MainView {
    pub(in crate::mainview) fn begin_grok_move(
        &mut self,
        tab: u64,
        selected: Result<(Bot, Uuid)>,
        test: bool,
        route: bool,
    ) -> bool {
        self.inspect_grok(
            tab,
            selected,
            if route {
                Action::Route
            } else if test {
                Action::Ask
            } else {
                Action::Prepare
            },
        )
    }

    pub(in crate::mainview) fn confirm_grok_reply(
        &mut self,
        tab: u64,
        bot: koru_ai_core::bots::BotId,
        profile: Uuid,
        selection: String,
    ) -> bool {
        let Some(Ok(saved)) = self
            .asking_bot_tab_mut(tab, bot)
            .and_then(|v| v.cloud_selection())
            .map(|r| r.cloned())
        else {
            return self.open_cloud_setup(Err(CHANGED));
        };
        if self.tabs().active_tab().id != tab || saved.id != bot {
            return self.open_cloud_setup(Err(CHANGED));
        }
        self.inspect_grok(tab, Ok((saved, profile)), Action::Confirmed(selection))
    }

    fn inspect_grok(&mut self, tab: u64, selected: Result<(Bot, Uuid)>, action: Action) -> bool {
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
            let route = matches!(action, Action::Route)
                || matches!(&action,Action::Confirmed(v) if super::is_chat(v));
            let wake = self.agent.wake_proxy();
            if std::thread::Builder::new()
                .name("grok-prepare".into())
                .spawn(move || {
                    let _ = send.send(read(&selected, profile, route));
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
            action,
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
        if !valid {
            return self.open_cloud_setup(Err(CHANGED));
        }
        let selection = match result {
            Ok(selection) => selection,
            Err(reason) => return self.open_cloud_setup(Err(reason)),
        };
        match p.action {
            Action::Prepare => self.open_cloud_setup(Ok(selection)),
            Action::Ask | Action::Route => {
                if self.confirm.is_some() {
                    return self
                        .open_cloud_setup(Err("Finish the open question and try Grok again."));
                }
                self.toast = None;
                self.confirm = Some((
                    if selection.starts_with("m1.") {
                        koru_ui::Confirm::asking(
                            "Move chat to local Firecracker?",
                            "For 10 minutes, Send uses this Bot’s VM login and quota. The VM saves plain chat history and new messages. Desktop control gives access to that login. Use test data only. Koru files, tools and schedules stay here.",
                            "Move chat",
                            "Cancel",
                        )
                    } else if selection.starts_with("r1.") {
                        koru_ui::Confirm::asking(
                            "Return chat to Windows?",
                            "The last VM session did not confirm shutdown. Check for unfinished work before retrying. This restores local routing once the VM is off.",
                            "Return to Windows",
                            "Cancel",
                        )
                    } else {
                        koru_ui::Confirm::asking(
                            "Test a Grok reply in the VM?",
                            "Send one timestamp using this Bot’s saved VM account. This uses subscription quota. Your messages and Routines stay here.",
                            "Send once",
                            "Cancel",
                        )
                    },
                    crate::mainview::trash::ConfirmSubject::SendGrokTest {
                        tab: p.tab,
                        bot: p.selected.id,
                        profile: p.profile,
                        selection,
                    },
                ));
                true
            }
            Action::Confirmed(expected) if expected == selection && super::is_chat(&selection) => {
                self.begin_cloud_check(Ok(selection))
            }
            Action::Confirmed(expected) if expected == selection => {
                let stamp = chrono::Utc::now().timestamp();
                self.begin_cloud_check(Ok(format!("t1.{}.{stamp}", &selection[3..])))
            }
            Action::Confirmed(_) => self.open_cloud_setup(Err(CHANGED)),
        }
    }
}
#[cfg(test)]
mod tests;
