// SPDX-License-Identifier: MPL-2.0
//! Standalone Chats owns local drafts. The cloud preview uses the workspace
//! dialog, which also owns sign-in, checkout and the move after creation.
use super::*;
use crate::bots::view::new_bot::{NewBotDialog, Outcome};

#[derive(Default)]
pub(super) struct Creation {
    pub workspace_name: Option<String>,
    dialog: Option<Box<NewBotDialog>>,
    parked: bool,
    folder_for: Option<BotId>,
    faces: koru_draw::face::FaceClock,
    pose_due: Option<Instant>,
    was_signing_in: bool,
}

impl Creation {
    pub fn visible(&self) -> bool {
        self.dialog.is_some() && !self.parked
    }
    pub fn dialog(&self) -> Option<&NewBotDialog> {
        self.dialog.as_deref().filter(|_| !self.parked)
    }
    pub fn dialog_mut(&mut self) -> Option<&mut NewBotDialog> {
        self.dialog.as_deref_mut().filter(|_| !self.parked)
    }
    pub fn deadline(&self) -> Option<Instant> {
        let dialog = self.dialog.as_ref()?;
        if self.parked && !dialog.held() {
            return None;
        }
        dialog
            .deadline(Instant::now())
            .into_iter()
            .chain(self.pose_due)
            .chain(crate::agent_sign_in::deadline())
            .min()
    }
    pub fn folder_request(&mut self) -> Option<koru_workspace_host::PaneRequest> {
        let dialog = self.dialog_mut()?;
        let start = dialog.take_folder_request()?;
        self.folder_for = Some(dialog.draft_bot()?);
        Some(koru_workspace_host::PaneRequest::ChooseAiChatFolder {
            title: t(crate::format::lang(), Words::BotsFolder).to_owned(),
            start,
        })
    }
    pub fn folder_chosen(&mut self, path: &std::path::Path) -> bool {
        let Some(bot) = self.folder_for.take() else {
            return false;
        };
        self.dialog
            .as_mut()
            .is_some_and(|dialog| dialog.draft_bot() == Some(bot) && dialog.folder_chosen(path))
    }
}

impl Chats {
    pub(super) fn start_creation(&mut self) -> bool {
        if self.compact || cfg!(all(windows, feature = "cloud-bot-preview")) {
            return self.forward(Forward::Create);
        }
        let Some(scope) = self.scope else {
            return false;
        };
        if self.roster.writes_blocked()
            || self.roster.room_form().is_some()
            || self.voice.consent.is_some()
        {
            return false;
        }
        self.capture = None;
        self.menu = None;
        self.list_tip.clear();
        self.creation.parked = false;
        self.creation.faces.set_reduced_motion(
            koru_workspace_host::environment::reduced_motion().unwrap_or(false),
        );
        if let Some(dialog) = self.creation.dialog_mut() {
            dialog.set_viewport(self.viewport);
        } else {
            self.creation.dialog = Some(Box::new(NewBotDialog::open(
                scope.workspace,
                self.creation.workspace_name.clone(),
                crate::bots::first_bot::channel_root_here(),
                self.viewport,
            )));
        }
        self.deadline = Some(Instant::now());
        true
    }

    pub(super) fn settle_creation(&mut self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::Ignored => return false,
            Outcome::Changed => {}
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Outcome::ChooseCloud | Outcome::ViewPodPlans | Outcome::Subscribe => {
                return self.forward(Forward::Create);
            }
            Outcome::Cancel => {
                self.creation.dialog = None;
                self.creation.folder_for = None;
            }
            Outcome::Park | Outcome::ManageAgents => {
                self.creation.parked = true;
                self.creation.pose_due = None;
                if matches!(outcome, Outcome::ManageAgents) {
                    self.forward(Forward::Request(ChatRequest::AgentSettings));
                }
            }
            Outcome::SignInAgent(key) => {
                if crate::agent_sign_in::view(&key).uses_terminal {
                    self.creation.parked = true;
                    self.creation.pose_due = None;
                }
                self.forward(Forward::Request(ChatRequest::SignInAgent(key)));
            }
            Outcome::SignInAgentTerminal(key) => {
                self.creation.parked = true;
                self.creation.pose_due = None;
                self.forward(Forward::Request(ChatRequest::SignInAgentTerminal(key)));
            }
            Outcome::OpenAgentSignIn(key) => {
                self.forward(Forward::Request(ChatRequest::OpenAgentSignIn(key)));
            }
            Outcome::CancelAgentSignIn(key) => {
                self.forward(Forward::Request(ChatRequest::CancelAgentSignIn(key)));
            }
            Outcome::UpdateAgent(key) => {
                if koru_cli_updates::catalogue::known(&key).is_none() {
                    self.creation.parked = true;
                    self.creation.pose_due = None;
                }
                self.forward(Forward::Request(ChatRequest::UpdateAgent(key)));
            }
        }
        self.deadline = Some(Instant::now());
        true
    }

    pub(super) fn advance_creation(&mut self, now: Instant) -> bool {
        let creation = &mut self.creation;
        let Some(dialog) = creation.dialog.as_mut() else {
            return false;
        };
        if creation.parked && !dialog.held() {
            return false;
        }
        let settings = crate::bots::catalog::AgentSettings {
            hidden: crate::ai_chat_view::hidden_agents(),
            order: crate::ai_chat_view::agent_order(),
            favorites: crate::ai_chat_view::favorite_models(),
            default_agent: crate::ai_chat_view::agent_defaults().agent,
        };
        let actions = standalone_runtime_actions(dialog);
        let finished_sign_in = creation.was_signing_in && !actions.signing_in;
        creation.was_signing_in = actions.signing_in;
        if finished_sign_in {
            dialog.refresh_readiness();
        }
        let mut changed = dialog.pass(crate::search::gateway_root(), &settings);
        changed |= dialog.set_runtime_actions(actions);
        if let Some(news) = dialog.take_creation_news() {
            changed |= self.roster.know_creation(news);
        }
        if !dialog.created() {
            creation.faces.set_working(!creation.parked, now);
            creation.faces.set_window_focused(self.focused);
            changed |= creation.pose_due.is_some_and(|at| at <= now);
            creation.pose_due = creation.faces.deadline(now);
            dialog.set_face_clock(&creation.faces);
            return changed;
        }
        let mut view = creation.dialog.take().unwrap().into_tab();
        creation.folder_for = None;
        creation.pose_due = None;
        self.roster.owe_lifecycle_refresh();
        let chat = view.chat_id();
        let _ = view.take_created();
        // A parked creation may finish while the user is in another chat.
        self.visits
            .entry(chat)
            .or_insert_with(|| Visit::Bot(Box::new(view)));
        if !creation.parked {
            self.select_chat(chat);
        }
        true
    }
}

fn standalone_runtime_actions(
    dialog: &NewBotDialog,
) -> crate::bots::view::new_bot::AgentRuntimeActions {
    let Some(key) = dialog.selected_agent_key() else {
        return crate::bots::view::new_bot::AgentRuntimeActions::default();
    };
    let key = key.as_str();
    let sign_in = crate::agent_sign_in::view(key);
    let update = (dialog.agent_needs_update()
        && (koru_cli_updates::catalogue::known(key).is_some()
            || koru_session_profiles::MANAGED_PROVIDER_REGISTRATIONS
                .iter()
                .any(|reg| reg.kind == key && reg.update_command.is_some())))
    .then_some(crate::bots::view::new_bot::AgentUpdateState {
        versions: None,
        running: false,
    });
    crate::bots::view::new_bot::AgentRuntimeActions {
        can_sign_in: sign_in.can_sign_in,
        signing_in: sign_in.signing_in,
        sign_in_url_ready: sign_in.url_ready,
        sign_in_failed: sign_in.failed,
        sign_in_terminal: sign_in.terminal_fallback,
        update,
    }
}
