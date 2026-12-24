// SPDX-License-Identifier: MPL-2.0

//! **Dictation into a chat's composer** (koru-ai D103): the side pane's, or a
//! chat tab's.
//!
//! The words travel the path every surface's do — the shell's one
//! controller, `MainView::dictate`, and the composer's own
//! `DictationTarget` — so this is only what is different about a chat:
//!
//! - **Where it goes.** The pane is a field (`FieldId::Ai`), which routing
//!   already knew. A chat tab takes no character the container routes — its
//!   surface owns its keys — so it has no `EditableTarget` of its own; a
//!   dictation reaches its composer when the active tab is a chat and nothing
//!   else would take the words, and `LiveDictation::chat_tab` records it.
//! - **What is shown.** Not the floating listening chip: the composer's
//!   footer becomes the recording row — waveform, timer, ✕, ■ — so the
//!   status is handed to the chat surface instead, and no meter deadline is
//!   kept here.
//! - **What a press and a key mean.** A chat's dictation is a recording
//!   (`View::dictation_records`): ✕ throws it away, ■ and any press on the
//!   composer or any key stop it and keep its words, and a press elsewhere
//!   stops it and still lands.
//! - **How it starts.** The composer's microphone asks
//!   (`ChatSurface::take_wants_dictation`), and the shell begins it exactly as
//!   it begins `/dictate`.

use std::time::Instant;

use koru_ai_ui::{
    ChatSurface, DictationDownload, DictationPress, DictationShown, MicrophoneAsk,
    MicrophoneDevice, Microphones,
};
use koru_dictation::{DictationAction, Stage, State, Status};
use koru_ui::dictation::ComposeInto;
use koru_workspace_host::PaneRequest;
use koru_workspace_host::routing::{EditableTarget, FieldId};
use koru_workspace_host::voice_devices;
use koru_workspace_host::voice_prefs::{self, InputChoice, ModelTier};

use crate::mainview::MainView;
use crate::mainview::tab_rules::KoruTabs;

/// Which chat composer a dictation is going into.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum ChatDictation {
    /// The Koru AI side pane's.
    Pane,
    /// The chat tab's at this index of the focused group.
    Tab(usize),
    Page(uuid::Uuid),
}

/// **What the composer draws about a session**: its level, whether the
/// microphone is open, whether the last words are being finished, and whether
/// the selected model streams live. Never the words.
pub(crate) fn shown(status: Status) -> DictationShown {
    DictationShown {
        level: status.level.step(),
        listening: status.stage == Stage::Live && status.worker == State::Listening,
        finishing: status.stage == Stage::Finalising || status.worker == State::Finalising,
        realtime: voice_prefs::tier() == ModelTier::HighAccuracy,
    }
}

/// **What a chat's microphone panel shows**: the Settings page's list and
/// value — the devices the voice worker last listed
/// (`voice_devices::known`), the *Microphone* preference, and the gesture,
/// *Hold to record* being push-to-talk.
pub(crate) fn microphones() -> Microphones {
    Microphones {
        devices: voice_devices::known()
            .into_iter()
            .map(|device| MicrophoneDevice::new(device.name, device.default))
            .collect(),
        chosen: voice_prefs::input().name().map(str::to_owned),
        hold: !voice_prefs::toggle(),
    }
}

impl MainView {
    /// The chat composer the running dictation is going into, if it is one.
    pub(crate) fn chat_dictation(&self) -> Option<ChatDictation> {
        let live = self.dictation.as_ref()?;
        if let Some(id) = live.page {
            return Some(ChatDictation::Page(id));
        }
        if live.chat_tab {
            return Some(ChatDictation::Tab(live.tab));
        }
        (live.target == EditableTarget::Field(FieldId::Ai)).then_some(ChatDictation::Pane)
    }

    fn chat_surface(&self, which: ChatDictation) -> Option<&ChatSurface> {
        match which {
            ChatDictation::Pane => Some(&self.ai_chat),
            ChatDictation::Page(id) => self
                .page_surface()
                .filter(|_| self.page_visit() == Some(id)),
            ChatDictation::Tab(index) => self
                .tabs()
                .get(index)
                .and_then(|tab| tab.view.chat_view())
                .map(|view| view.dictation_surface()),
        }
    }

    fn chat_surface_mut(&mut self, which: ChatDictation) -> Option<&mut ChatSurface> {
        match which {
            ChatDictation::Pane => Some(&mut self.ai_chat),
            ChatDictation::Page(id) => {
                if self.page_visit() == Some(id) {
                    self.page_surface_mut()
                } else {
                    None
                }
            }
            ChatDictation::Tab(index) => self
                .tabs_mut()
                .get_mut(index)
                .and_then(|tab| tab.view.chat_view_mut())
                .map(|view| view.dictation_surface_mut()),
        }
    }

    /// **Whether the active chat tab takes a dictation** that nothing else
    /// would: no blocker over the window, the pane not holding the keyboard,
    /// and the active tab a chat — the same answer a typed character gets.
    pub(crate) fn chat_tab_takes_dictation(&self) -> bool {
        !self.blockers().is_blocking()
            && !(self.ai_visible() && self.ai_focused)
            && self.tabs().active_tab().view.chat_view().is_some()
    }

    /// Perform `action` on the composer of the chat tab at `tab`.
    pub(crate) fn dictate_chat_tab(&mut self, tab: usize, action: &DictationAction) -> bool {
        self.dictate_chat(ChatDictation::Tab(tab), action)
    }

    pub(crate) fn dictate_page(&mut self, id: uuid::Uuid, action: &DictationAction) -> bool {
        self.dictate_chat(ChatDictation::Page(id), action)
    }
    fn dictate_chat(&mut self, which: ChatDictation, action: &DictationAction) -> bool {
        let Some(surface) = self.chat_surface_mut(which) else {
            return false;
        };
        compose_chat(surface, action)
    }

    /// Arm sending the active chat composer's message once its stopping
    /// dictation commits.
    pub(crate) fn arm_chat_dictation_send(&mut self) {
        if let Some(which) = self.chat_dictation()
            && let Some(surface) = self.chat_surface_mut(which)
        {
            surface.arm_dictation_send();
        }
    }

    /// Remember which chat composer initiated a *Switch to High accuracy*
    /// upgrade so the subsequent model download renders inline inside that
    /// composer rather than in the global toast.
    pub(crate) fn arm_chat_voice_download(&mut self) {
        let target = self.chat_dictation().or_else(|| {
            if let Some(id) = self.page_dictation_target() {
                Some(ChatDictation::Page(id))
            } else if self.ai_visible() && self.ai_focused {
                Some(ChatDictation::Pane)
            } else if self.tabs().active_tab().view.chat_view().is_some() {
                Some(ChatDictation::Tab(self.tabs().active()))
            } else {
                None
            }
        });
        self.chat_voice_download = target;
    }

    /// Push inline High accuracy download progress into the armed chat
    /// composer, or clear any inline download state when `download` is `None`.
    pub(crate) fn set_chat_voice_download(&mut self, download: Option<DictationDownload>) -> bool {
        match download {
            Some(download) => {
                let Some(which) = self.chat_voice_download else {
                    return false;
                };
                if let Some(surface) = self.chat_surface_mut(which) {
                    surface.set_dictation_download(Some(download));
                    return true;
                }
                self.chat_voice_download = None;
                false
            }
            None => {
                let armed = self.chat_voice_download.take().is_some();
                let mut changed = self.ai_chat.set_dictation_download(None);
                if let Some(chat) = self.page_surface_mut() {
                    changed |= chat.set_dictation_download(None);
                }
                for (_, group) in self.panes.iter_groups_mut() {
                    for tab in group.iter_tabs_mut() {
                        if let Some(view) = tab.view.chat_view_mut() {
                            changed |= view.dictation_surface_mut().set_dictation_download(None);
                        }
                    }
                }
                armed || changed
            }
        }
    }

    /// **Hand the chat what it shows**, or take it away. `Some(changed)` when
    /// a chat answered: a session going into one, or any chat that was showing
    /// a recording when the session ended. `None` leaves the status to the
    /// listening chip.
    pub(crate) fn show_chat_dictation(&mut self, status: Option<Status>) -> Option<bool> {
        let now = Instant::now();
        match status {
            Some(status) => {
                let which = self.chat_dictation()?;
                let surface = self.chat_surface_mut(which)?;
                Some(surface.show_dictation(Some(shown(status)), now))
            }
            None => {
                // The session has ended, and `LiveDictation` with it: every
                // chat lets its row go. Free — one `Option` each.
                let mut changed = self.ai_chat.show_dictation(None, now);
                if let Some(chat) = self.page_surface_mut() {
                    changed |= chat.show_dictation(None, now);
                }
                for tab in self.tabs_mut().iter_mut() {
                    if let Some(view) = tab.view.chat_view_mut() {
                        changed |= view.dictation_surface_mut().show_dictation(None, now);
                    }
                }
                changed.then_some(true)
            }
        }
    }

    /// **What a press at `(x, y)` means to the chat that records**, in window
    /// coordinates. `None` when no chat records, or the press is not on its
    /// composer.
    pub(crate) fn chat_dictation_press(&self, x: f32, y: f32) -> Option<DictationPress> {
        match self.chat_dictation()? {
            ChatDictation::Page(id) => {
                let (x, y) = self.page_composer_point(x, y)?;
                self.chat_surface(ChatDictation::Page(id))?
                    .dictation_press_at(x, y)
            }
            ChatDictation::Pane => {
                if !self.ai_visible() {
                    return None;
                }
                // The pane's surface is laid out in window coordinates.
                self.ai_chat.dictation_press_at(x, y)
            }
            ChatDictation::Tab(index) => {
                // Only the tab showing can be pressed.
                if index != self.tabs().active() {
                    return None;
                }
                let (lx, ly) = self.to_leaf(x, y);
                self.chat_surface(ChatDictation::Tab(index))?
                    .dictation_press_at(lx, ly)
            }
        }
    }

    /// **Whether a chat in this window shows its microphone panel**, so the
    /// shell holds the voice worker's level meter open: the pane's while the
    /// pane shows, or the showing chat tab of any group. A `bool` per
    /// surface — the shell asks on every pass.
    pub(crate) fn chat_meter_wanted(&self) -> bool {
        self.page_surface()
            .is_some_and(ChatSurface::microphone_meter_wanted)
            || (self.ai_visible() && self.ai_chat.microphone_meter_wanted())
            || self.panes.iter_groups().any(|(_, group)| {
                group
                    .active_tab()
                    .view
                    .chat_view()
                    .is_some_and(|view| view.dictation_surface().microphone_meter_wanted())
            })
    }

    /// **The level the meter heard**, to every chat whose panel shows it.
    /// Answers whether a bar moved.
    pub(crate) fn push_chat_meter_level(&mut self, level: u8) -> bool {
        let mut changed = self.ai_chat.set_microphone_level(level);
        if let Some(chat) = self.page_surface_mut() {
            changed |= chat.set_microphone_level(level);
        }
        for (_, group) in self.panes.iter_groups_mut() {
            if let Some(view) = group.active_view().chat_view_mut() {
                changed |= view.dictation_surface_mut().set_microphone_level(level);
            }
        }
        changed
    }

    /// **Hand every chat in this window what its microphone panel shows**:
    /// the pane's surface and each chat tab's. Answers whether any open panel
    /// changed.
    pub(crate) fn push_chat_microphones(&mut self) -> bool {
        let microphones = microphones();
        let mut changed = self.ai_chat.set_microphones(microphones.clone());
        if let Some(chat) = self.page_surface_mut() {
            changed |= chat.set_microphones(microphones.clone());
        }
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.iter_tabs_mut() {
                if let Some(view) = tab.view.chat_view_mut() {
                    changed |= view
                        .dictation_surface_mut()
                        .set_microphones(microphones.clone());
                }
            }
        }
        changed
    }

    /// **Do what a chat's microphone panel asked** — the pane's or the
    /// active chat tab's. Called on the press or key that asked, inside the
    /// shell's input guard, so a choice is saved by the stroke that made it,
    /// as a choice on the Settings page is.
    ///
    /// The list is asked for the way the Settings page asks: on the shell's
    /// worker thread, never here. A choice and *Hold to record* are the
    /// person's *Voice* preferences (`voice_prefs`), so the Settings tabs'
    /// mirrors follow them and the next dictation records from the device.
    pub(crate) fn serve_chat_microphones(&mut self) -> bool {
        let mut cancel_download = self.ai_chat.take_wants_cancel_voice_download();
        let mut asks = self.ai_chat.take_microphone_asks();
        if let Some(chat) = self.page_surface_mut() {
            cancel_download |= chat.take_wants_cancel_voice_download();
            asks.extend(chat.take_microphone_asks());
        }
        if let Some(view) = self.tabs_mut().active_view().chat_view_mut() {
            let surface = view.dictation_surface_mut();
            cancel_download |= surface.take_wants_cancel_voice_download();
            asks.extend(surface.take_microphone_asks());
        }
        if cancel_download {
            self.ask_pane(PaneRequest::CancelVoiceDownload);
        }
        if asks.is_empty() {
            return cancel_download;
        }
        let mut moved = false;
        for ask in asks {
            match ask {
                MicrophoneAsk::List => {
                    self.ask_pane(PaneRequest::AskVoiceDevices);
                }
                MicrophoneAsk::Choose(name) => {
                    voice_prefs::set_input(
                        name.map_or(InputChoice::SystemDefault, InputChoice::named),
                    );
                    moved = true;
                }
                MicrophoneAsk::Hold(hold) => {
                    voice_prefs::set_toggle(!hold);
                    moved = true;
                }
            }
        }
        if moved {
            self.push_voice_preferences();
        }
        self.push_chat_microphones() | moved | cancel_download
    }

    /// **A chat's microphone was pressed**: the pane's, which also takes the
    /// keyboard so the dictation is routed there, or the active chat tab's.
    pub(crate) fn take_chat_wants_dictation(&mut self) -> bool {
        if self.page_dictation_target().is_some()
            && self
                .page_surface_mut()
                .is_some_and(ChatSurface::take_wants_dictation)
        {
            return true;
        }
        if self.ai_chat.take_wants_dictation() {
            self.blur_page();
            self.ai_focused = true;
            return true;
        }
        self.tabs_mut()
            .active_view()
            .chat_view_mut()
            .is_some_and(|view| view.dictation_surface_mut().take_wants_dictation())
    }
}

#[cfg(test)]
mod tests;

pub(crate) fn compose_chat(surface: &mut ChatSurface, action: &DictationAction) -> bool {
    // A keyboard shortcut bypasses the microphone button. Only gate the
    // start so an existing composition can still be committed or canceled.
    if matches!(action, DictationAction::Begin { .. }) && surface.awaiting_model() {
        return false;
    }
    let handled = {
        let mut compose = ComposeInto::Held(surface.dictation_composer());
        match action {
            DictationAction::Begin { .. } => compose.begin(),
            DictationAction::Update { text, .. } => {
                compose.update(text.as_str());
                true
            }
            DictationAction::Commit { text, .. } => {
                compose.commit(text.as_str());
                true
            }
            DictationAction::Cancel { .. } => {
                compose.cancel();
                true
            }
        }
    };
    match action {
        DictationAction::Commit { .. } => {
            surface.finish_armed_dictation_send();
        }
        DictationAction::Cancel { .. } => {
            surface.clear_dictation_send();
        }
        _ => {}
    }
    handled
}
