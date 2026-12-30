// SPDX-License-Identifier: MPL-2.0

use super::MainView;
use crate::cloud_desktop::words::{self, word};
use crate::mainview::{MenuAction, trash::ConfirmSubject};
use koru_agent_wire::{AccountCommand, AccountStage};
use koru_ai_core::bots::BotId;
use koru_i18n::{Key, t};
use koru_ui::{Confirm, button::SignInMethod};
use koru_workspace_host::{
    PaneRequest,
    account_ui::{self, CommandFailure, CommandSubmissionId},
};

#[derive(Clone)]
pub(in crate::mainview) enum CloudEntry {
    Draft,
    Bulk,
    BulkSelected(Vec<BotId>),
    Move(uuid::Uuid, MenuAction),
    Checkout,
}

pub(super) struct Prompt {
    entry: CloudEntry,
    home: Option<koru_core::WorkspaceId>,
    method: Option<SignInMethod>,
    submission: Option<CommandSubmissionId>,
    generation: Option<u64>,
    stage: AccountStage,
}

impl MainView {
    pub(in crate::mainview) fn cloud_choice_signed_in(&mut self, entry: CloudEntry) -> bool {
        if self.move_account().is_some() {
            return true;
        }
        if self.confirm.is_none() {
            self.cloud_watch.account_prompt = Some(Prompt {
                entry,
                home: self.current_workspace(),
                method: None,
                submission: None,
                generation: None,
                stage: self.account_state.stage,
            });
            self.show_cloud_account_prompt(false);
        }
        false
    }

    fn show_cloud_account_prompt(&mut self, failed: bool) {
        let Some(prompt) = &self.cloud_watch.account_prompt else {
            return;
        };
        let lang = crate::format::lang();
        let cancel = t(lang, Key::RunCancelAction);
        let stage = self.account_state.stage;
        let dialog = if failed
            || (prompt.method.is_none()
                && matches!(
                    stage,
                    AccountStage::SignedOut
                        | AccountStage::Cancelled
                        | AccountStage::Failed
                        | AccountStage::Unavailable
                )) {
            Confirm::for_sign_in(
                word(&words::SETUP),
                if failed || stage == AccountStage::Failed {
                    word(&words::SIGNIN_FAILED)
                } else {
                    word(&words::SETUP_BODY)
                },
                lang,
            )
        } else if stage == AccountStage::AwaitingAccountCreation && prompt.submission.is_none() {
            let surface = account_ui::project_for_lang(&self.account_state, None, lang);
            Confirm::asking(
                surface.title,
                surface.body,
                t(lang, Key::AccountCreationConfirm),
                cancel,
            )
            .declaring_no_default()
        } else if let Some(method) = prompt.method {
            let body = match method {
                SignInMethod::Google => Key::BrowserSigninBodyGoogle,
                SignInMethod::Apple => Key::BrowserSigninBodyApple,
                SignInMethod::Email => Key::BrowserSigninBodyEmail,
            };
            Confirm::asking(t(lang, Key::BrowserSigninTitle), t(lang, body), "", cancel)
                .declaring_no_default()
        } else {
            let surface = account_ui::project_for_lang(&self.account_state, None, lang);
            Confirm::asking(surface.title, surface.body, "", cancel).declaring_no_default()
        };
        self.confirm = Some((dialog, ConfirmSubject::SignInForCloudMove));
    }

    fn submit_cloud_account(&mut self, command: AccountCommand) -> bool {
        let Some(prompt) = &mut self.cloud_watch.account_prompt else {
            return false;
        };
        let submission = CommandSubmissionId::next();
        prompt.submission = Some(submission);
        self.ask_pane(PaneRequest::AccountTracked {
            submission,
            owner_scope: self.account_state.active_scope,
            command,
        });
        self.show_cloud_account_prompt(false);
        true
    }

    pub(in crate::mainview) fn start_cloud_account_method(&mut self, method: SignInMethod) -> bool {
        let Some(prompt) = &mut self.cloud_watch.account_prompt else {
            return false;
        };
        if prompt.submission.is_some()
            || !matches!(
                self.account_state.stage,
                AccountStage::SignedOut
                    | AccountStage::Cancelled
                    | AccountStage::Failed
                    | AccountStage::Unavailable
            )
        {
            return false;
        }
        prompt.method = Some(method);
        prompt.generation = None;
        let locale = crate::format::lang().tag().to_owned();
        self.submit_cloud_account(match method {
            SignInMethod::Google => AccountCommand::StartGoogle { locale, ab: None },
            SignInMethod::Apple => AccountCommand::StartApple { locale, ab: None },
            SignInMethod::Email => AccountCommand::StartEmailBrowser { locale, ab: None },
        })
    }

    pub(in crate::mainview) fn cloud_account_command_admitted(
        &mut self,
        admission: account_ui::CommandAdmission,
    ) -> bool {
        if let Some(index) = self
            .cloud_watch
            .cancelled_starts
            .iter()
            .position(|id| *id == admission.submission)
        {
            self.cloud_watch.cancelled_starts.swap_remove(index);
            return self.ask_pane(PaneRequest::AccountOwned {
                owner_scope: admission.owner_scope,
                command: AccountCommand::Cancel {
                    generation: admission.generation,
                },
            });
        }
        if let Some(prompt) = &mut self.cloud_watch.account_prompt
            && prompt.submission == Some(admission.submission)
        {
            prompt.generation = Some(admission.generation);
        }
        false
    }

    pub(in crate::mainview) fn cloud_account_command_failed(
        &mut self,
        failure: CommandFailure,
    ) -> bool {
        self.cloud_watch
            .cancelled_starts
            .retain(|id| *id != failure.submission);
        if !matches!(self.confirm, Some((_, ConfirmSubject::SignInForCloudMove))) {
            return false;
        }
        let Some(prompt) = &mut self.cloud_watch.account_prompt else {
            return false;
        };
        if prompt.submission != Some(failure.submission) {
            return false;
        }
        prompt.submission = None;
        prompt.method = None;
        self.show_cloud_account_prompt(matches!(
            self.account_state.stage,
            AccountStage::SignedOut
                | AccountStage::Cancelled
                | AccountStage::Failed
                | AccountStage::Unavailable
        ));
        true
    }

    pub(in crate::mainview) fn update_cloud_account_prompt(&mut self) -> bool {
        if !matches!(self.confirm, Some((_, ConfirmSubject::SignInForCloudMove))) {
            return false;
        }
        if self.move_account().is_some() {
            self.confirm = None;
            return self.close_cloud_account(true);
        }
        let Some(prompt) = &mut self.cloud_watch.account_prompt else {
            return false;
        };
        let stage = self.account_state.stage;
        if prompt.stage == stage {
            return false;
        }
        prompt.stage = stage;
        prompt.submission = None;
        if matches!(
            stage,
            AccountStage::Failed
                | AccountStage::Cancelled
                | AccountStage::SignedOut
                | AccountStage::Unavailable
                | AccountStage::NotConfigured
        ) {
            prompt.method = None;
        }
        self.show_cloud_account_prompt(false);
        true
    }

    pub(in crate::mainview) fn answer_cloud_account(&mut self, confirmed: bool) -> bool {
        if confirmed && self.account_state.stage == AccountStage::AwaitingAccountCreation {
            return self.submit_cloud_account(AccountCommand::ConfirmAccountCreation);
        }
        if !confirmed && let Some(prompt) = &self.cloud_watch.account_prompt {
            let command = if self.account_state.stage == AccountStage::AwaitingAccountCreation {
                Some(AccountCommand::CancelAccountCreation)
            } else if prompt.method.is_none() {
                None
            } else if let Some(generation) = prompt.generation {
                Some(AccountCommand::Cancel { generation })
            } else if let Some(id) = prompt.submission {
                // Cancel only the browser operation admitted for this click.
                self.cloud_watch.cancelled_starts.push(id);
                None
            } else {
                Some(AccountCommand::Cancel {
                    generation: self.account_state.generation,
                })
            };
            if let Some(command) = command {
                self.ask_pane(PaneRequest::AccountOwned {
                    owner_scope: self.account_state.active_scope,
                    command,
                });
            }
        }
        self.close_cloud_account(false)
    }

    fn close_cloud_account(&mut self, signed_in: bool) -> bool {
        let parked = std::mem::take(&mut self.first_bot.cloud_prompt);
        let Some(prompt) = self.cloud_watch.account_prompt.take() else {
            return true;
        };
        if self.current_workspace() != prompt.home {
            return true;
        }
        match prompt.entry {
            CloudEntry::Draft => {
                if parked {
                    self.open_new_bot_dialog();
                }
                if signed_in {
                    let checkout = self.needs_pod_subscription();
                    if let Some(dialog) = &mut self.first_bot.dialog {
                        dialog.cloud = true;
                        dialog.checkout = checkout;
                    } else if let Some((dialog, _)) = self.first_bot.embedded.borrow_mut().as_mut()
                    {
                        dialog.cloud = true;
                        dialog.checkout = checkout;
                    }
                }
            }
            CloudEntry::Bulk if signed_in => {
                self.ask_bulk_move(false);
            }
            CloudEntry::BulkSelected(bots) if signed_in => {
                self.ask_bulk_move_for(&bots, false);
            }
            CloudEntry::Move(id, action) if signed_in => {
                self.choose_bot_roster_action(Some(BotId::from_uuid(id)), action);
            }
            CloudEntry::Checkout if signed_in => {
                self.begin_plan_test();
            }
            _ => {}
        }
        true
    }
}
