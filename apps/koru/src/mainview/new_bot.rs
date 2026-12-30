// SPDX-License-Identifier: MPL-2.0

//! **The window's half of the first-bot experience** (QUESTIONS O155): the
//! embedded *New bot* surface in the content area when a workspace has no
//! Bots, the *New bot* modal dialog over the window, and the one clock every
//! Bot face in this window is posed from.
//!
//! - **The embedded surface** ([`crate::bots::view::new_bot::NewBotDialog`]) is
//!   drawn in the content area while the Bots panel is what the navigator shows
//!   and its roster has answered that the workspace has no Bot
//!   ([`MainView::bots_empty_visible`]). It takes the content area's presses,
//!   wheel events and keys, so the tab drawn under it sees none; another
//!   navigator view, or a Bot, brings the tab back.
//! - **The modal dialog** ([`crate::bots::view::new_bot::NewBotDialog`]) is a
//!   blocker layer (`routing::Layer::NewBot`): every key and press is its while
//!   it stands. Both presentations share the exact same create form command
//!   path; when the owner answers that the Bot is made, the host is that Bot's
//!   tab and is put in the strip here.
//! - **The faces** move only while their Bot is working, and the face picked
//!   in the standing *New bot* surface (modal or embedded) moves while it is on
//!   screen. Which Bots are working is read from what the window already holds:
//!   the roster's activity read, and the status the chat pass gives every Bot
//!   tab's conversation. Nothing is asked for it and nothing is scanned on a
//!   timer; the one deadline is the clock's own, and there is none while
//!   neither a working Bot's face nor a *New bot* surface is on screen.

use std::cell::RefCell;
use std::time::Instant;

use accesskit::{Action, ActionData, Role};
use koru_ai_core::bots::BotId;
use koru_draw::el;
use koru_i18n::{Key as Words, t};
use koru_workspace_host::accessibility::{
    ControlPart, ObjectKey, Occurrence, Revision, SemanticNode,
};
use koru_workspace_host::routing::Blockers;
use vello::Scene;
use vello::kurbo::Affine;
use winit::keyboard::{Key, ModifiersState};
use winit::window::CursorIcon;

use super::MainView;
use super::accessibility::Shell;
use super::tab::{Tab, TabView};
use crate::bots::view::new_bot::{self, NewBotDialog, Outcome};

/// The first-bot surfaces' state in the window.
#[derive(Default)]
pub(super) struct FirstBot {
    /// The modal dialog, while it stands. Boxed: it holds a whole Bot tab.
    pub(super) dialog: Option<Box<NewBotDialog>>,
    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(super) cloud_prompt: bool,
    /// The modal dialog put aside while its agents are set up (or while a
    /// tracked terminal sign-in / update tab runs): its draft — name, face,
    /// agent — for the workspace it was opened in. *New bot* there brings it
    /// back as it was.
    pub(super) parked: Option<(Box<NewBotDialog>, koru_store_core::ids::WorkspaceId)>,
    /// Tracked terminal key (`sign-in:<key>` or `update:<key>`) that parked
    /// the modal dialog so the user could finish an interactive CLI step;
    /// once that terminal session ends, the parked modal reopens automatically.
    pub(super) terminal_return: Option<String>,
    /// **The embedded *New bot* surface** shown in the content area when the
    /// workspace has no Bots yet, paired with the workspace it was created for.
    /// `RefCell` lets read-only accessibility and cursor queries lazily seed it
    /// for the current workspace without spawning threads or touching disk.
    pub(super) embedded: RefCell<Option<(Box<NewBotDialog>, koru_store_core::ids::WorkspaceId)>>,
    /// Set when the user switches to or opens a tab while the empty Bots
    /// surface is standing, so the tab they asked for is not hidden behind it.
    /// Cleared when returning to (or re-clicking) the Bots rail view.
    pub(super) embedded_dismissed: bool,
    /// **The window's one face clock.** Every face in the roster and in a
    /// Bot tab's header is posed from it, so they share one deadline.
    pub(super) faces: koru_draw::face::FaceClock,
    /// The clock's deadline as last handed to the loop: a pass at or after
    /// it owes a repaint, because a step of the motion has passed.
    faces_due: Option<Instant>,
}

impl MainView {
    // ------------------------------------------------------------ the dialog

    /// **Open the *New bot* surface** for the window's workspace: the
    /// navigator heading's `+`, the launcher, the menu, the welcome card, or
    /// the Assign to Bot picker's *New bot* row. When the embedded surface is
    /// already visible in the content area for this workspace, focus its name
    /// field rather than stacking a duplicate modal over it. Any menu goes; a
    /// modal already standing stays as it is. `false` with no workspace to
    /// create in.
    pub(super) fn open_new_bot_dialog(&mut self) -> bool {
        let Some(home) = self
            .current_workspace()
            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()))
        else {
            return false;
        };
        self.open_new_bot_dialog_in(home)
    }

    /// Open the *New bot* modal (or focus the embedded empty-Bots surface when
    /// it is already visible for `home`) for a specific workspace.
    pub(super) fn open_new_bot_dialog_in(
        &mut self,
        home: koru_store_core::ids::WorkspaceId,
    ) -> bool {
        if !crate::bots::shown() {
            return false;
        }
        if self.first_bot.dialog.is_some() {
            return true;
        }
        let embedded_here = self.bots_empty_visible()
            && self
                .current_workspace()
                .is_some_and(|id| id.as_uuid() == home.as_uuid());
        if embedded_here {
            self.dismiss_settings_menus();
            self.nested = None;
            self.submenu = None;
            self.menu = None;
            self.place_chooser = None;
            self.tooltip.clear();
            self.explore.clear_focus();
            self.ai_focused = false;
            if self.ensure_bots_empty()
                && let Some((dialog, _)) = self.first_bot.embedded.borrow_mut().as_mut()
            {
                dialog.close_style_menu();
                dialog.focus_name();
            }
            self.sync_bot_faces(Instant::now());
            return true;
        }
        // A draft put aside for Settings or parked while held comes back in its
        // own workspace; another workspace starts afresh, and an unheld draft
        // is let go.
        let parked = self.first_bot.parked.take();
        let (reused, keep_parked) = match parked {
            Some((dialog, at)) if at == home => (Some(dialog), None),
            Some((dialog, at)) if dialog.held() => (None, Some((dialog, at))),
            _ => (None, None),
        };
        self.first_bot.parked = keep_parked;
        self.dismiss_settings_menus();
        self.nested = None;
        self.submenu = None;
        self.menu = None;
        self.place_chooser = None;
        self.tooltip.clear();
        let mut dialog = match reused {
            Some(mut dialog) => {
                dialog.set_viewport(self.viewport);
                dialog
            }
            None => Box::new(NewBotDialog::open(
                home,
                self.workspace_name(home),
                crate::bots::first_bot::channel_root_here(),
                self.viewport,
            )),
        };
        let actions = self.new_bot_runtime_actions(&dialog);
        dialog.set_runtime_actions(actions);
        self.first_bot.terminal_return = None;
        self.first_bot.dialog = Some(dialog);
        // The picked face moves from the dialog's first frame: the clock is
        // told the dialog stands now, not at the next pass.
        self.sync_bot_faces(Instant::now());
        true
    }

    /// Whether the modal dialog stands: the blocker table's question.
    pub(super) fn new_bot_open(&self) -> bool {
        // Both creation forms use the same exclusive modal layer.
        self.first_bot.dialog.is_some() || self.explore.bots().room_form().is_some()
    }

    /// Act on what a gesture in the modal dialog asked for.
    fn settle_new_bot(&mut self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::Ignored => false,
            Outcome::Changed => true,
            Outcome::Cancel => {
                // Nothing was sent: the draft goes, and the keyboard is
                // back where it was.
                self.first_bot.dialog = None;
                true
            }
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Outcome::ViewPodPlans => self.open_pod_pricing(),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Outcome::Subscribe => self.open_pod_plans(None),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Outcome::ChooseCloud => {
                if self.cloud_choice_signed_in(super::cloud_setup::CloudEntry::Draft) {
                    let checkout = self.needs_pod_subscription();
                    if let Some(dialog) = &mut self.first_bot.dialog {
                        dialog.cloud = true;
                        dialog.checkout = checkout;
                    }
                } else if let Some(home) = self.current_workspace() {
                    self.first_bot.parked = self.first_bot.dialog.take().map(|dialog| {
                        (
                            dialog,
                            koru_store_core::ids::WorkspaceId::from_uuid(home.as_uuid()),
                        )
                    });
                    self.first_bot.cloud_prompt = true;
                }
                true
            }
            Outcome::Park => {
                // Keep a held creation parked instead of opening the retired
                // full-tab create screen: `maintain_new_bot` keeps advancing it
                // and *New bot* brings the modal back on the same draft.
                if let Some(dialog) = self.first_bot.dialog.take()
                    && let Some(home) = dialog.home().or_else(|| {
                        self.current_workspace()
                            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()))
                    })
                {
                    self.first_bot.parked = Some((dialog, home));
                }
                true
            }
            Outcome::ManageAgents => {
                // **Settings, and only Settings** (Steven, 2026-12-03): the
                // dialog steps aside with its draft — name, face, agent —
                // and *New bot* brings it back as it was. It no longer
                // becomes the old create tab.
                if let Some(dialog) = self.first_bot.dialog.take()
                    && let Some(home) = dialog.home().or_else(|| {
                        self.current_workspace()
                            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()))
                    })
                {
                    self.first_bot.parked = Some((dialog, home));
                }
                self.open_settings_page(koru_settings_ui::PageId::AgentProviders)
            }
            Outcome::SignInAgent(key) => match crate::agent_sign_in::start(&key) {
                crate::agent_sign_in::StartResult::StartedInBackground => {
                    self.sync_agent_providers();
                    self.sync_open_new_bot_actions();
                    true
                }
                crate::agent_sign_in::StartResult::NeedsTerminal => {
                    self.park_new_bot_for_terminal(format!("sign-in:{key}"));
                    self.run_agent_sign_in(&key)
                }
                crate::agent_sign_in::StartResult::Unavailable => false,
            },
            Outcome::SignInAgentTerminal(key) => {
                self.park_new_bot_for_terminal(format!("sign-in:{key}"));
                self.sign_in_agent_in_terminal(&key)
            }
            Outcome::OpenAgentSignIn(key) => self.open_agent_sign_in_page(&key),
            Outcome::CancelAgentSignIn(key) => {
                let changed = self.cancel_agent_sign_in(&key);
                self.sync_open_new_bot_actions();
                changed
            }
            Outcome::UpdateAgent(key) => {
                if self.update_agent_cli_or_check(&key) {
                    self.sync_agent_providers();
                    self.sync_open_new_bot_actions();
                    true
                } else {
                    self.park_new_bot_for_terminal(format!("update:{key}"));
                    self.run_agent_update(&key)
                }
            }
        }
    }

    /// Act on what a gesture in the embedded surface asked for.
    fn settle_bots_empty(&mut self, outcome: Outcome) -> bool {
        match outcome {
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Outcome::ViewPodPlans => self.open_pod_pricing(),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Outcome::Subscribe => self.open_pod_plans(None),
            #[cfg(all(windows, feature = "cloud-bot-preview"))]
            Outcome::ChooseCloud => {
                if self.cloud_choice_signed_in(super::cloud_setup::CloudEntry::Draft) {
                    let checkout = self.needs_pod_subscription();
                    if let Some((dialog, _)) = self.first_bot.embedded.borrow_mut().as_mut() {
                        dialog.cloud = true;
                        dialog.checkout = checkout;
                    }
                }
                true
            }
            Outcome::Ignored => false,
            Outcome::Changed => true,
            Outcome::Cancel | Outcome::Park => false,
            Outcome::ManageAgents => {
                // Keep the embedded draft in place while Settings opens; when
                // Settings is closed, the draft returns as the user left it.
                if let Some((dialog, _)) = self.first_bot.embedded.borrow_mut().as_mut() {
                    dialog.close_style_menu();
                }
                self.open_settings_page(koru_settings_ui::PageId::AgentProviders)
            }
            Outcome::SignInAgent(key) => {
                let changed = self.sign_in_agent(&key);
                self.sync_open_new_bot_actions();
                changed
            }
            Outcome::SignInAgentTerminal(key) => {
                let changed = self.sign_in_agent_in_terminal(&key);
                self.sync_open_new_bot_actions();
                changed
            }
            Outcome::OpenAgentSignIn(key) => self.open_agent_sign_in_page(&key),
            Outcome::CancelAgentSignIn(key) => {
                let changed = self.cancel_agent_sign_in(&key);
                self.sync_open_new_bot_actions();
                changed
            }
            Outcome::UpdateAgent(key) => {
                let changed = self.update_agent(&key);
                self.sync_open_new_bot_actions();
                changed
            }
        }
    }

    /// Park the modal *New bot* dialog while a tracked terminal sign-in or
    /// update tab runs so the terminal is not hidden behind the modal scrim.
    fn park_new_bot_for_terminal(&mut self, tracked_key: String) {
        if let Some(dialog) = self.first_bot.dialog.take()
            && let Some(home) = dialog.home().or_else(|| {
                self.current_workspace()
                    .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()))
            })
        {
            self.first_bot.parked = Some((dialog, home));
            self.first_bot.terminal_return = Some(tracked_key);
        }
    }

    /// Bring a modal *New bot* dialog back once the terminal tab it parked for
    /// finishes, provided the window is still on that draft's workspace with
    /// no other modal in front.
    pub(super) fn reopen_parked_new_bot_after_terminal(&mut self) -> bool {
        let Some(_tracked) = self.first_bot.terminal_return.take() else {
            return false;
        };
        if self.new_bot_open() || self.blockers() != Blockers::None {
            return false;
        }
        let current = self
            .current_workspace()
            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()));
        let matches_home = self
            .first_bot
            .parked
            .as_ref()
            .is_some_and(|(_, home)| current == Some(*home));
        if matches_home {
            self.open_new_bot_dialog()
        } else {
            false
        }
    }

    /// Compute live local sign-in and update actions for `dialog`'s selected
    /// agent from the shared sign-in engine and CLI updater state.
    pub(super) fn new_bot_runtime_actions(
        &self,
        dialog: &NewBotDialog,
    ) -> new_bot::AgentRuntimeActions {
        let Some(key) = dialog.selected_agent_key() else {
            return new_bot::AgentRuntimeActions::default();
        };
        let key = key.as_str();
        let sign_in = crate::agent_sign_in::view(key);
        let update = if let Some(offer) = self.agent_cli_update(key) {
            Some(new_bot::AgentUpdateState {
                versions: Some((offer.installed, offer.latest)),
                running: offer.running || self.agent_cli_updating(key),
            })
        } else if self.agent_cli_updating(key) || self.terminal_agent_update_running(key) {
            Some(new_bot::AgentUpdateState {
                versions: None,
                running: true,
            })
        } else if dialog.agent_needs_update()
            && (koru_cli_updates::catalogue::known(key).is_some()
                || koru_session_profiles::MANAGED_PROVIDER_REGISTRATIONS
                    .iter()
                    .any(|reg| reg.kind == key && reg.update_command.is_some()))
        {
            Some(new_bot::AgentUpdateState {
                versions: None,
                running: false,
            })
        } else {
            None
        };
        new_bot::AgentRuntimeActions {
            can_sign_in: sign_in.can_sign_in,
            signing_in: sign_in.signing_in,
            sign_in_url_ready: sign_in.url_ready,
            sign_in_failed: sign_in.failed,
            sign_in_terminal: sign_in.terminal_fallback,
            update,
        }
    }

    fn sync_open_new_bot_actions(&mut self) {
        if let Some(dialog) = self.first_bot.dialog.take() {
            let actions = self.new_bot_runtime_actions(&dialog);
            let mut dialog = dialog;
            dialog.set_runtime_actions(actions);
            self.first_bot.dialog = Some(dialog);
        }
        let taken = self.first_bot.embedded.borrow_mut().take();
        if let Some((mut dialog, ws)) = taken {
            let actions = self.new_bot_runtime_actions(&dialog);
            dialog.set_runtime_actions(actions);
            *self.first_bot.embedded.borrow_mut() = Some((dialog, ws));
        }
    }

    /// Ask every standing, parked, or embedded *New bot* surface to re-probe
    /// agent readiness (after sign-in, CLI update, or host provider update).
    pub(super) fn refresh_new_bot_readiness(&mut self) {
        if let Some(dialog) = self.first_bot.dialog.as_mut() {
            dialog.refresh_readiness();
        }
        if let Some((dialog, _)) = self.first_bot.parked.as_mut() {
            dialog.refresh_readiness();
        }
        if let Some((dialog, _)) = self.first_bot.embedded.borrow_mut().as_mut() {
            dialog.refresh_readiness();
        }
    }

    /// Put a completed Bot tab into the tab strip.
    fn push_bot_dialog_tab(&mut self, dialog: NewBotDialog) -> bool {
        debug_assert!(dialog.created(), "only completed Bots enter the tab strip");
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        let cloud = dialog.cloud && dialog.created();
        self.record_jump();
        self.tabs_mut().push(Tab::bot(dialog.into_tab()));
        self.mark_tab_widths_stale();
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if cloud {
            self.move_active_bot_to_cloud();
        }
        true
    }

    /// Put the modal dialog's newly created Bot tab in front.
    fn new_bot_into_tab(&mut self) -> bool {
        let Some(dialog) = self.first_bot.dialog.take() else {
            return false;
        };
        self.push_bot_dialog_tab(*dialog)
    }

    /// Run one wake pass on a standing *New bot* surface (modal or embedded):
    /// fold link/catalog updates, forward unfinished-creation news to the
    /// roster, and open the window's folder chooser when requested.
    fn pass_new_bot_dialog(&mut self, dialog: &mut NewBotDialog) -> bool {
        let settings = self.bot_agent_settings();
        let mut changed = dialog.pass(crate::search::gateway_root(), &settings);
        let actions = self.new_bot_runtime_actions(dialog);
        changed |= dialog.set_runtime_actions(actions);
        #[cfg(all(windows, feature = "cloud-bot-preview"))]
        if dialog.cloud && dialog.checkout && !self.needs_pod_subscription() {
            dialog.checkout = false;
            changed = true;
        }
        if let Some(creation) = dialog.take_creation_news() {
            changed |= self.explore.bots_mut().know_creation(creation);
        }
        if let Some(start) = dialog.take_folder_request()
            && let Some(draft) = dialog.draft_bot()
        {
            // The window's existing folder dialog, the create form's own
            // door: its answer comes back by the draft's BotId.
            self.bot_create_folder_ask = Some(draft);
            self.ai_chat_folder_ask = None;
            self.ask_pane(koru_workspace_host::PaneRequest::ChooseAiChatFolder {
                title: t(crate::format::lang(), Words::BotsFolder).to_owned(),
                start,
            });
        }
        changed
    }

    /// **The pass for both *New bot* surfaces**, on the window's wake path:
    /// the standing modal dialog if open, and the embedded surface while it is
    /// visible (or while an embedded creation is still in flight).
    pub(super) fn maintain_new_bot(&mut self) -> bool {
        let mut changed = false;
        if let Some(mut dialog) = self.first_bot.dialog.take() {
            dialog.set_viewport(self.viewport);
            changed |= self.pass_new_bot_dialog(&mut dialog);
            let created = dialog.created();
            self.first_bot.dialog = Some(dialog);
            if created {
                // The roster lists the new Bot once the tab says it was made
                // (`refresh_bot_tabs`, `take_created`).
                changed |= self.new_bot_into_tab();
            }
        }
        if let Some((mut dialog, ws)) = self.first_bot.parked.take() {
            if dialog.held() {
                changed |= self.pass_new_bot_dialog(&mut dialog);
                if dialog.created() {
                    changed |= self.push_bot_dialog_tab(*dialog);
                } else {
                    self.first_bot.parked = Some((dialog, ws));
                }
            } else {
                self.first_bot.parked = Some((dialog, ws));
            }
        }
        if self.bots_empty_visible() {
            if self.ensure_bots_empty() {
                let taken = self.first_bot.embedded.borrow_mut().take();
                if let Some((mut dialog, ws)) = taken {
                    dialog.set_area(self.content());
                    dialog.set_keyboard_active(self.bots_empty_keyboard_active());
                    changed |= self.pass_new_bot_dialog(&mut dialog);
                    if dialog.created() {
                        changed |= self.push_bot_dialog_tab(*dialog);
                    } else {
                        *self.first_bot.embedded.borrow_mut() = Some((dialog, ws));
                    }
                }
            }
        } else {
            // Once the workspace has Bots, drop an idle embedded draft; if an
            // embedded creation is still held while the user briefly looks at
            // Settings or Trash, keep advancing it so completion still opens
            // the new Bot tab.
            let has_bots = {
                let roster = self.explore.bots();
                roster.load() == crate::bots::roster::Load::Ready && !roster.bots().is_empty()
            };
            let current_ws = self
                .current_workspace()
                .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()));
            let taken = self.first_bot.embedded.borrow_mut().take();
            if let Some((mut dialog, ws)) = taken {
                if dialog.held() {
                    changed |= self.pass_new_bot_dialog(&mut dialog);
                    if dialog.created() {
                        changed |= self.push_bot_dialog_tab(*dialog);
                    } else {
                        *self.first_bot.embedded.borrow_mut() = Some((dialog, ws));
                    }
                } else if !has_bots && current_ws == Some(ws) {
                    dialog.close_style_menu();
                    *self.first_bot.embedded.borrow_mut() = Some((dialog, ws));
                }
            }
        }
        changed
    }

    /// When either *New bot* surface next owes a pass. `None` while no dialog
    /// stands and the embedded surface is neither visible nor holding a
    /// creation.
    pub(super) fn new_bot_deadline(&self) -> Option<Instant> {
        let now = Instant::now();
        let modal = self
            .first_bot
            .dialog
            .as_ref()
            .and_then(|dialog| dialog.deadline(now));
        let parked = self
            .first_bot
            .parked
            .as_ref()
            .filter(|(dialog, _)| dialog.held())
            .and_then(|(dialog, _)| dialog.deadline(now));
        let embedded = self
            .first_bot
            .embedded
            .borrow()
            .as_ref()
            .filter(|(dialog, _)| self.bots_empty_visible() || dialog.held())
            .and_then(|(dialog, _)| dialog.deadline(now));
        [modal, parked, embedded].into_iter().flatten().min()
    }

    /// The folder dialog answered for `draft`: `Some` when the draft is the
    /// standing modal's, a parked modal's, or the embedded surface's, with
    /// whether the folder joined it.
    pub(super) fn new_bot_folder_chosen(
        &mut self,
        draft: BotId,
        chosen: &std::path::Path,
    ) -> Option<bool> {
        if let Some(dialog) = self.first_bot.dialog.as_mut()
            && dialog.draft_bot() == Some(draft)
        {
            return Some(dialog.folder_chosen(chosen));
        }
        if let Some((dialog, _)) = self.first_bot.parked.as_mut()
            && dialog.draft_bot() == Some(draft)
        {
            return Some(dialog.folder_chosen(chosen));
        }
        if let Some((dialog, _)) = self.first_bot.embedded.borrow_mut().as_mut()
            && dialog.draft_bot() == Some(draft)
        {
            return Some(dialog.folder_chosen(chosen));
        }
        None
    }

    /// A key while the modal dialog stands. Always handled: it is modal.
    pub(super) fn new_bot_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if let Some(form) = self.explore.bots_mut().room_form_mut() {
            return form.key(&mut self.engine, key, text, mods);
        }
        let Some(dialog) = self.first_bot.dialog.as_mut() else {
            return false;
        };
        let outcome = dialog.key(key, text, mods);
        self.settle_new_bot(outcome);
        true
    }

    /// A press while the modal dialog stands: it goes no further, whatever it
    /// landed on.
    pub(super) fn new_bot_mouse_down(&mut self, x: f32, y: f32) -> bool {
        if let Some(form) = self.explore.bots_mut().room_form_mut() {
            return form.press(&mut self.engine, x, y);
        }
        let Some(dialog) = self.first_bot.dialog.as_mut() else {
            return false;
        };
        let outcome = dialog.mouse_down(x, y);
        self.settle_new_bot(outcome);
        true
    }

    pub(super) fn new_bot_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if let Some(form) = self.explore.bots_mut().room_form_mut() {
            return form.hover(&mut self.engine, x, y);
        }
        self.first_bot
            .dialog
            .as_mut()
            .is_some_and(|dialog| dialog.mouse_move(x, y))
    }

    pub(super) fn new_bot_mouse_up(&mut self) -> bool {
        if let Some(form) = self.explore.bots_mut().room_form_mut() {
            return form.release();
        }
        self.first_bot
            .dialog
            .as_mut()
            .is_some_and(|dialog| dialog.mouse_up())
    }

    pub(super) fn new_bot_scroll(&mut self, dy: f32) -> bool {
        if let Some(form) = self.explore.bots_mut().room_form_mut() {
            return form.scroll(dy);
        }
        self.first_bot
            .dialog
            .as_mut()
            .is_some_and(|dialog| dialog.scroll_by(dy))
    }

    pub(super) fn new_bot_cursor(&self) -> Option<CursorIcon> {
        if let Some(form) = self.explore.bots().room_form() {
            return Some(form.cursor(self.pointer.0, self.pointer.1));
        }
        let dialog = self.first_bot.dialog.as_ref()?;
        Some(dialog.cursor(self.pointer.0, self.pointer.1))
    }

    pub(super) fn draw_new_bot(&mut self, scene: &mut Scene, root: Affine) {
        if let Some(form) = self.explore.bots_mut().room_form_mut() {
            form.draw(scene, root, &mut self.engine, self.viewport);
            return;
        }
        let Some(mut dialog) = self.first_bot.dialog.take() else {
            return;
        };
        dialog.set_viewport(self.viewport);
        dialog.draw(scene, root, &mut self.engine);
        self.first_bot.dialog = Some(dialog);
    }

    // ------------------------------------------- the dialog, to a screen reader

    /// The modal dialog in full: a dialog named *New bot*, every control under
    /// it by the element that draws it.
    pub(super) fn new_bot_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        if let Some(form) = self.explore.bots().room_form() {
            return form.semantics(cx.window, cx.view);
        }
        dialog_semantics(self.first_bot.dialog.as_ref()?, cx)
    }

    /// The control the modal dialog's keyboard is on.
    pub(super) fn new_bot_focus(&self, cx: &Shell) -> Option<Occurrence> {
        if let Some(form) = self.explore.bots().room_form() {
            return Some(form.focused(cx.window, cx.view));
        }
        let dialog = self.first_bot.dialog.as_ref()?;
        Some(occurrence_of(cx, dialog.focus()))
    }

    /// Whether a request names the standing modal dialog or one of its controls.
    pub(super) fn new_bot_is_target(&self, target: Occurrence) -> bool {
        if let Some(form) = self.explore.bots().room_form() {
            return form.is_target(target);
        }
        self.first_bot.dialog.is_some() && new_bot_key(target).is_some()
    }

    /// Do what a client asked of one of the modal dialog's controls.
    pub(super) fn new_bot_action(
        &mut self,
        target: Occurrence,
        action: Action,
        data: Option<&ActionData>,
    ) -> bool {
        if let Some(form) = self.explore.bots_mut().room_form_mut() {
            return form.action(&mut self.engine, target, action, data);
        }
        if !self.new_bot_is_target(target) {
            return false;
        }
        let Some(key) = new_bot_key(target) else {
            return false;
        };
        let Some(dialog) = self.first_bot.dialog.as_mut() else {
            return false;
        };
        let outcome = apply_dialog_action(dialog, key, action, data);
        self.settle_new_bot(outcome)
    }

    /// Fold the first-bot surfaces into the chrome's fingerprint: whether
    /// each is there, and what a client would hear differently.
    pub(super) fn revise_first_bot(&self, rev: &mut Revision) {
        if let Some(form) = self.explore.bots().room_form() {
            rev.byte(2);
            form.revise(rev);
            return;
        }
        match &self.first_bot.dialog {
            Some(dialog) => {
                rev.byte(1);
                dialog.revise(rev);
            }
            None => {
                rev.byte(0);
            }
        }
        let empty = self.bots_empty_visible();
        rev.bool(empty);
        rev.bool(self.bots_empty_keyboard_active());
        if empty
            && self.ensure_bots_empty()
            && let Some((dialog, _)) = self.first_bot.embedded.borrow().as_ref()
        {
            dialog.revise(rev);
        }
    }

    // --------------------------------------------------- the embedded surface

    /// **Whether the embedded *New bot* surface is what the content area
    /// shows**: the Bots panel is the navigator's view and is open, its roster
    /// answered that this workspace has no Bot, and the tab in front is not
    /// one the view would be wrong to cover — a Bot tab (e.g. a Bot's
    /// conversation a link opened), settings, feedback, or the Trash. A
    /// roster still loading, or one the service did not answer, is never
    /// *no Bots*.
    pub(super) fn bots_empty_visible(&self) -> bool {
        use crate::bots::roster::Load;
        crate::bots::shown()
            && self.sidebar.is_open()
            && self.explore.showing_bots()
            && !self.first_bot.embedded_dismissed
            && self.current_workspace().is_some()
            && !self.profile_wait_visible()
            && {
                let roster = self.explore.bots();
                roster.load() == Load::Ready && roster.bots().is_empty()
            }
            // A tab the person opened from beside it is theirs to see: the
            // Trash too (2026-11-23), where the Bots they trashed are, or
            // the column's own Trash row would open it out of sight.
            && !matches!(
                self.tabs().active_tab().view,
                TabView::Bot(_) | TabView::Settings(_) | TabView::Feedback(_) | TabView::Trash(_)
            )
    }

    /// Hide the embedded *New bot* surface when the user switches to or opens
    /// a tab, so the tab they chose is immediately visible instead of staying
    /// covered by the empty Bots screen. Returns whether the surface was
    /// visible.
    pub(super) fn dismiss_bots_empty(&mut self) -> bool {
        let was_visible = self.bots_empty_visible();
        if self.explore.showing_bots() {
            self.first_bot.embedded_dismissed = true;
        }
        was_visible
    }

    /// Allow the embedded *New bot* surface to show again (when the user
    /// selects or re-selects the Bots rail view). Returns whether it became
    /// visible.
    pub(super) fn reveal_bots_empty(&mut self) -> bool {
        let was_dismissed = self.first_bot.embedded_dismissed;
        self.first_bot.embedded_dismissed = false;
        was_dismissed && self.bots_empty_visible()
    }

    /// Whether the embedded surface currently owns keyboard focus (not the
    /// sidebar, the right-hand AI pane, or a blocking modal over the window).
    fn bots_empty_keyboard_active(&self) -> bool {
        self.bots_empty_visible()
            && !self.explore.has_focus()
            && !(self.ai_visible() && self.ai_focused)
            && !self.new_bot_open()
            && self.blockers() == Blockers::None
    }

    /// Ensure the embedded *New bot* surface exists for the active workspace
    /// and has the current content rect, keyboard-active flag, and face clock.
    fn ensure_bots_empty(&self) -> bool {
        if !self.bots_empty_visible() {
            return false;
        }
        let Some(home) = self
            .current_workspace()
            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()))
        else {
            return false;
        };
        let area = self.content();
        let active = self.bots_empty_keyboard_active();
        let mut slot = self.first_bot.embedded.borrow_mut();
        let replace = !matches!(slot.as_ref(), Some((_, ws)) if *ws == home);
        if replace {
            *slot = Some((
                Box::new(NewBotDialog::embedded(
                    home,
                    self.workspace_name(home),
                    crate::bots::first_bot::channel_root_here(),
                    area,
                )),
                home,
            ));
        }
        if let Some((dialog, _)) = slot.as_mut() {
            dialog.set_area(area);
            dialog.set_keyboard_active(active);
            dialog.set_face_clock(&self.first_bot.faces);
        }
        true
    }

    /// Whether the embedded view is what is under `(x, y)`: a gesture there is
    /// the view's, never the covered tab's.
    pub(super) fn bots_empty_covers(&self, x: f32, y: f32) -> bool {
        self.bots_empty_visible() && self.content().contains(x, y)
    }

    /// Whether a text-selection drag is active in the embedded surface's name
    /// field.
    pub(super) fn bots_empty_dragging(&self) -> bool {
        self.bots_empty_visible()
            && self
                .first_bot
                .embedded
                .borrow()
                .as_ref()
                .is_some_and(|(dialog, _)| dialog.is_dragging())
    }

    /// Close an open avatar-style dropdown on the embedded surface when a
    /// press lands outside the content area.
    pub(super) fn dismiss_bots_empty_menu(&mut self) -> bool {
        self.first_bot
            .embedded
            .borrow_mut()
            .as_mut()
            .is_some_and(|(dialog, _)| dialog.close_style_menu())
    }

    pub(super) fn draw_bots_empty(&mut self, scene: &mut Scene, root: Affine) {
        if !self.ensure_bots_empty() {
            return;
        }
        if let Some((dialog, _)) = self.first_bot.embedded.borrow().as_ref() {
            dialog.draw(scene, root, &mut self.engine);
        }
    }

    /// A press in the content area while the embedded surface is there.
    pub(super) fn bots_empty_mouse_down(&mut self, x: f32, y: f32) -> bool {
        if !self.bots_empty_covers(x, y) {
            return false;
        }
        self.ai_focused = false;
        if !self.ensure_bots_empty() {
            return true;
        }
        let outcome = self
            .first_bot
            .embedded
            .borrow_mut()
            .as_mut()
            .map_or(Outcome::Ignored, |(dialog, _)| dialog.mouse_down(x, y));
        self.settle_bots_empty(outcome);
        true
    }

    pub(super) fn bots_empty_mouse_move(&mut self, x: f32, y: f32) -> bool {
        if !self.bots_empty_visible() {
            return self
                .first_bot
                .embedded
                .borrow_mut()
                .as_mut()
                .is_some_and(|(dialog, _)| dialog.clear_hover());
        }
        if !self.bots_empty_covers(x, y) && !self.bots_empty_dragging() {
            return self
                .first_bot
                .embedded
                .borrow_mut()
                .as_mut()
                .is_some_and(|(dialog, _)| dialog.clear_hover());
        }
        if !self.ensure_bots_empty() {
            return false;
        }
        self.first_bot
            .embedded
            .borrow_mut()
            .as_mut()
            .is_some_and(|(dialog, _)| dialog.mouse_move(x, y))
    }

    pub(super) fn bots_empty_mouse_up(&mut self) -> bool {
        self.first_bot
            .embedded
            .borrow_mut()
            .as_mut()
            .is_some_and(|(dialog, _)| dialog.mouse_up())
    }

    pub(super) fn bots_empty_scroll(&mut self, dy: f32) -> bool {
        if !self.ensure_bots_empty() {
            return false;
        }
        self.first_bot
            .embedded
            .borrow_mut()
            .as_mut()
            .is_some_and(|(dialog, _)| dialog.scroll_by(dy))
    }

    /// The pointer over the embedded surface's controls.
    pub(super) fn bots_empty_cursor(&self) -> Option<CursorIcon> {
        if !self.bots_empty_covers(self.pointer.0, self.pointer.1) {
            return None;
        }
        if !self.ensure_bots_empty() {
            return Some(CursorIcon::Default);
        }
        self.first_bot
            .embedded
            .borrow()
            .as_ref()
            .map(|(dialog, _)| dialog.cursor(self.pointer.0, self.pointer.1))
    }

    /// **A key that would otherwise reach the tab in front**, while the
    /// embedded surface covers it: `Some` always, so a hidden tab never takes
    /// a key, and `Some(true)` when the surface used it.
    pub(super) fn bots_empty_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Option<bool> {
        if !self.bots_empty_visible() {
            return None;
        }
        if !self.ensure_bots_empty() {
            return Some(false);
        }
        let outcome = self
            .first_bot
            .embedded
            .borrow_mut()
            .as_mut()
            .map_or(Outcome::Ignored, |(dialog, _)| dialog.key(key, text, mods));
        Some(self.settle_bots_empty(outcome))
    }

    /// The embedded *New bot* surface under the content region: a non-modal
    /// group named *New bot* with every control under it by the element that
    /// draws it.
    pub(super) fn bots_empty_semantics(&self, cx: &Shell) -> Option<SemanticNode> {
        if !self.ensure_bots_empty() {
            return None;
        }
        let published = self.first_bot.embedded.borrow().as_ref()?.0.published();
        let root = published.nodes.first()?;
        let children = root
            .children
            .iter()
            .map(|node| element_node(cx, new_bot::SURFACE, node, Some(&published.name)))
            .collect();
        Some(
            SemanticNode::new(
                cx.surface(new_bot::SURFACE, ControlPart::new(new_bot::ROOT.part)),
                Role::Group,
            )
            .with_label(t(cx.lang, Words::BotsNewBot))
            .with_bounds(published.panel)
            .with_children(children),
        )
    }

    /// The control the embedded surface's keyboard is on, while the embedded
    /// surface holds keyboard focus.
    pub(super) fn bots_empty_focus(&self, cx: &Shell) -> Option<Occurrence> {
        if !self.bots_empty_keyboard_active() || !self.ensure_bots_empty() {
            return None;
        }
        let slot = self.first_bot.embedded.borrow();
        let (dialog, _) = slot.as_ref()?;
        Some(occurrence_of(cx, dialog.focus()))
    }

    /// A client's click, focus, or text value on one of the embedded surface's
    /// controls.
    pub(super) fn bots_empty_action(
        &mut self,
        target: Occurrence,
        action: Action,
        data: Option<&ActionData>,
    ) -> bool {
        if !self.bots_empty_visible() {
            return false;
        }
        let Some(key) = new_bot_key(target) else {
            return false;
        };
        self.explore.clear_focus();
        self.ai_focused = false;
        if !self.ensure_bots_empty() {
            return false;
        }
        let outcome = self
            .first_bot
            .embedded
            .borrow_mut()
            .as_mut()
            .map_or(Outcome::Ignored, |(dialog, _)| {
                apply_dialog_action(dialog, key, action, data)
            });
        self.settle_bots_empty(outcome)
    }

    // --------------------------------------------------------------- faces

    /// **Pose every Bot face in this window**, from the one clock.
    ///
    /// A Bot is working when the roster's activity read says a reply of it
    /// is running (read only while the roster is shown), or when a Bot tab's
    /// conversation says so (the status the chat pass sets on every tab).
    /// The clock runs only while a working Bot's face is on screen: a row
    /// of the shown roster, or the header of a Bot tab in front; **or while
    /// a *New bot* surface (modal or embedded) is on screen**, whose picked
    /// face (its preview and that face's tile) moves by the same clock, so it
    /// adds no deadline of its own. `true` when a repaint is owed: the clock
    /// started or stopped, a step of the motion passed, or a header's pose
    /// moved.
    pub(super) fn sync_bot_faces(&mut self, now: Instant) -> bool {
        let (structural, pose_tick) = self.sync_bot_faces_detail(now);
        structural || pose_tick
    }

    /// Detailed face pass separating structural clock/active-tab changes from
    /// an ambient sidebar-face cadence tick (`(structural, pose_tick)`).
    pub(super) fn sync_bot_faces_detail(&mut self, now: Instant) -> (bool, bool) {
        let roster_shown = self.sidebar.is_open() && self.explore.showing_bots();
        let mut working: Vec<BotId> = if roster_shown {
            self.explore.bots().running_bots().collect()
        } else {
            Vec::new()
        };
        let mut shown = false;
        for (_, group) in self.panes.iter_groups() {
            let active = group.active();
            for (index, tab) in group.iter_tabs().enumerate() {
                let TabView::Bot(view) = &tab.view else {
                    continue;
                };
                let Some(bot) = view.bot() else {
                    continue;
                };
                if view.conversation_working() && !working.contains(&bot) {
                    working.push(bot);
                }
                shown |= index == active && working.contains(&bot);
            }
        }
        shown |= roster_shown
            && self
                .explore
                .bots()
                .bots()
                .iter()
                .any(|row| working.contains(&row.id));
        let embedded_visible = self.bots_empty_visible();
        // The *New bot* surface's picked face is on screen while either the
        // modal dialog stands or the embedded surface is visible.
        shown |= self.first_bot.dialog.is_some() || embedded_visible;
        let mut structural = self.first_bot.faces.set_working(shown, now);
        structural |= self.first_bot.faces.set_reduced_motion(self.reduced_motion);
        structural |= self.first_bot.faces.set_window_focused(self.window_focused);
        // A pass at or after the deadline last handed out: a step passed.
        let pose_tick = self.first_bot.faces_due.is_some_and(|due| now >= due);
        self.first_bot.faces_due = self.first_bot.faces.deadline(now);
        let clock = self.first_bot.faces.clone();
        self.explore.bots_mut().set_faces(&clock, &working);
        if let Some(dialog) = self.first_bot.dialog.as_mut() {
            dialog.set_face_clock(&clock);
            if pose_tick {
                structural = true;
            }
        }
        if embedded_visible && self.ensure_bots_empty() {
            if let Some((dialog, _)) = self.first_bot.embedded.borrow_mut().as_mut() {
                dialog.set_face_clock(&clock);
            }
            if pose_tick {
                structural = true;
            }
        }
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.active();
            for (index, tab) in group.iter_tabs_mut().enumerate() {
                let TabView::Bot(view) = &mut tab.view else {
                    continue;
                };
                // A tab behind another draws nothing: its face rests.
                let pose = match (index == active, view.bot(), view.avatar()) {
                    (true, Some(bot), Some(face)) => clock.pose(face, working.contains(&bot), now),
                    _ => koru_draw::face::FacePose::STILL,
                };
                let moved = view.set_face_pose(pose);
                structural |= moved && index == active;
            }
        }
        (structural, pose_tick)
    }

    /// **The one deadline every moving face shares**: the start of the
    /// clock's next step. `None` while neither a working Bot's face nor a
    /// *New bot* surface is on screen, and under reduced motion.
    pub(super) fn bot_faces_deadline(&self) -> Option<Instant> {
        self.bot_faces_deadline_at(Instant::now())
    }

    pub(super) fn bot_faces_deadline_at(&self, now: Instant) -> Option<Instant> {
        self.first_bot.faces.deadline(now)
    }

    /// The window's face clock, for a test to read.
    #[cfg(test)]
    pub(super) fn bot_faces(&self) -> &koru_draw::face::FaceClock {
        &self.first_bot.faces
    }
}

pub(super) fn dialog_semantics(dialog: &NewBotDialog, cx: &Shell) -> Option<SemanticNode> {
    let published = dialog.published();
    let root = published.nodes.first()?;
    let children = root
        .children
        .iter()
        .map(|node| element_node(cx, new_bot::SURFACE, node, Some(&published.name)))
        .collect();
    Some(
        SemanticNode::new(
            cx.surface(new_bot::SURFACE, ControlPart::new(new_bot::ROOT.part)),
            Role::Dialog,
        )
        .with_label(t(cx.lang, Words::BotsNewBot))
        .with_bounds(published.panel)
        .modal()
        .with_children(children),
    )
}

pub(super) fn apply_dialog_action(
    dialog: &mut NewBotDialog,
    key: el::Key,
    action: Action,
    data: Option<&ActionData>,
) -> Outcome {
    match (action, data) {
        (Action::Click, _) => dialog.accessibility_action(key, true),
        (Action::Focus, _) => dialog.accessibility_action(key, false),
        (Action::SetValue, Some(ActionData::Value(text))) if key == new_bot::NAME => {
            if dialog.accessibility_set_name(text) {
                Outcome::Changed
            } else {
                Outcome::Ignored
            }
        }
        _ => Outcome::Ignored,
    }
}

pub(super) fn occurrence_of(cx: &Shell, key: el::Key) -> Occurrence {
    let part = ControlPart::new(key.part);
    match key.object {
        el::Object::Model(id) => {
            Occurrence::model(cx.window, cx.view, uuid::Uuid::from_u128(id), part)
        }
        el::Object::Surface(name) => cx.surface(name, part),
    }
}

pub(super) fn new_bot_key(target: Occurrence) -> Option<el::Key> {
    let part = target.part.name();
    match target.object {
        ObjectKey::Surface(name) if name == new_bot::SURFACE => {
            Some(el::Key::surface(new_bot::SURFACE, part))
        }
        ObjectKey::Model(id) if part == new_bot::AGENT_PART => {
            Some(el::Key::model(id.as_u128(), new_bot::AGENT_PART))
        }
        _ => None,
    }
}

/// **One element of a first-bot surface as the window's node**: published
/// by its element's own key, so no two can share a node id; placed where the
/// frame placed it. `name` is the text of a field, which the element does not
/// hold.
pub(crate) fn element_node(
    cx: &Shell,
    surface: &'static str,
    node: &el::SemNode,
    name: Option<&str>,
) -> SemanticNode {
    let occurrence = match node.key {
        Some(key) => occurrence_of(cx, key),
        None => cx.surface(surface, ControlPart::new("root")),
    };
    let role = match node.role {
        el::Role::Button => Role::Button,
        el::Role::Heading => Role::Heading,
        el::Role::TextInput => Role::TextInput,
        el::Role::Image => Role::Image,
        // A sentence: a group with nothing under it is words to read.
        el::Role::Group if node.children.is_empty() => Role::Label,
        _ => Role::Group,
    };
    let mut out = SemanticNode::new(occurrence, role).with_bounds(node.bounds);
    out = match &node.name {
        Some(el::Name::Key(key)) => out.with_label(t(cx.lang, *key)),
        Some(el::Name::Text(text)) => out.with_label(text.clone()),
        None => out,
    };
    // A picked face, the chosen place and the chosen agent are pressed
    // buttons: `selected` on a button would take Invoke from it
    // (`accesskit_consumer::Node::is_invocable`), as the Bot tab's own
    // publisher found.
    if role == Role::Button
        && let Some(on) = node.selected
    {
        out = out.with_toggled(on);
    }
    if node.disabled {
        out = out.disabled(true);
    } else {
        out = out.with_actions(node.actions.iter().map(|action| match action {
            el::Action::Click => Action::Click,
            el::Action::Focus => Action::Focus,
        }));
    }
    if role == Role::TextInput {
        out = out.with_value(name.unwrap_or_default());
        if !node.disabled {
            out = out.with_action(Action::SetValue);
        }
    }
    out.with_children(
        node.children
            .iter()
            .map(|child| element_node(cx, surface, child, name))
            .collect(),
    )
}

#[cfg(test)]
mod tests;
