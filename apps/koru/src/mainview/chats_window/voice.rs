// SPDX-License-Identifier: MPL-2.0
//! Once accepted, speech belongs to that generation and that composer,
//! including when a click has already moved to another conversation.
use super::super::dictation::chat::{compose_chat, shown};
use super::*;
use koru_ai_ui::{ChatSurface, DictationPress};
use koru_dictation::{DictationAction, Status};

#[derive(Default)]
pub(super) struct Voice {
    target: Option<(ChatId, u64)>,
    pub(super) notice: Option<(Words, Instant)>,
    pub(super) consent: Option<koru_ui::Confirm>,
    pub(super) download: Option<ChatId>,
    pub(super) pending: VecDeque<koru_workspace_host::PaneRequest>,
}

impl Chats {
    pub(super) fn cancel_recording(&mut self) {
        if let Some((_, generation)) = self.voice.target {
            self.speech(&DictationAction::Cancel { generation });
        }
    }
    pub(super) fn recording(&self) -> bool {
        self.voice.target.is_some() || self.queue.as_ref().is_some_and(|q| q.recording_reply())
    }
    pub(super) fn can_speak(&self) -> bool {
        self.focus == Focus::Chat
            && self.menu.is_none()
            && self.voice.consent.is_none()
            && !self.room_chip
            && self
                .active
                .and_then(|id| self.visits.get(&id))
                .is_some_and(|v| v.conversation_visible() && v.conversation().is_some())
    }
    pub(super) fn speech(&mut self, action: &DictationAction) -> bool {
        if self.in_queue && self.voice.target.is_none() {
            if matches!(action, DictationAction::Begin { .. })
                && (self.focus != Focus::Chat
                    || self.voice.consent.is_some()
                    || self.menu.is_some())
            {
                return false;
            }
            return self.queue.as_mut().is_some_and(|q| q.dictate_reply(action));
        }
        if matches!(action, DictationAction::Begin { .. }) {
            if self.recording() || !self.can_speak() {
                return false;
            }
            if let Some(id) = self.active
                && self.active_chat().is_some_and(|s| compose_chat(s, action))
            {
                self.voice.target = Some((id, action.generation()));
                return true;
            }
            return false;
        }
        let Some((id, generation)) = self.voice.target else {
            return false;
        };
        if generation != action.generation() {
            return false;
        }
        let handled = self
            .visits
            .get_mut(&id)
            .and_then(|v| v.conversation_mut())
            .is_some_and(|s| {
                let handled = compose_chat(s, action);
                if action.closes() {
                    s.show_dictation(None, Instant::now());
                }
                handled
            });
        if action.closes() {
            self.voice.target = None;
        }
        handled
    }
    fn recording_surface(&mut self) -> Option<&mut ChatSurface> {
        let (id, _) = self.voice.target?;
        Some(self.visits.get_mut(&id)?.conversation_mut()?)
    }
    pub(super) fn status(&mut self, status: Option<Status>) -> bool {
        self.recording_surface()
            .is_some_and(|s| s.show_dictation(status.map(shown), Instant::now()))
    }
    pub(super) fn arm_send(&mut self) {
        if let Some(surface) = self.recording_surface() {
            surface.arm_dictation_send();
        }
    }
    pub(super) fn voice_press(&self, x: f32, y: f32) -> Option<DictationPress> {
        if self.in_queue
            && self
                .queue
                .as_ref()
                .is_some_and(|q| q.reply_mic_hit(x - self.body.x, y - self.body.y))
        {
            return Some(DictationPress::Stop);
        }
        let (id, _) = self.voice.target?;
        if self.creation.visible()
            || self.roster.room_form().is_some()
            || self.active != Some(id)
            || !self.body.contains(x, y)
        {
            return None;
        }
        let mut x = x - self.body.x;
        let mut y = y - self.body.y;
        if let Some(s) = self.small() {
            let body = s.view.body()?;
            if !body.contains(x, y) || s.view.showing_card() {
                return None;
            }
            x -= body.x;
            y -= body.y;
        }
        self.visits
            .get(&id)?
            .conversation()?
            .dictation_press_at(x, y)
    }
}

impl Chats {
    pub(super) fn voice_request(&mut self) -> bool {
        use koru_ai_ui::MicrophoneAsk;
        use koru_workspace_host::{
            PaneRequest,
            voice_prefs::{self, InputChoice},
        };
        let Some(chat) = self.active_chat() else {
            return false;
        };
        let cancel = chat.take_wants_cancel_voice_download();
        let asks = chat.take_microphone_asks();
        if cancel {
            self.voice
                .pending
                .push_back(PaneRequest::CancelVoiceDownload);
        }
        if asks.is_empty() {
            return cancel;
        }
        for ask in asks {
            match ask {
                MicrophoneAsk::List => self.voice.pending.push_back(PaneRequest::AskVoiceDevices),
                MicrophoneAsk::Choose(name) => voice_prefs::set_input(
                    name.map_or(InputChoice::SystemDefault, InputChoice::named),
                ),
                MicrophoneAsk::Hold(hold) => voice_prefs::set_toggle(!hold),
            }
        }
        self.voice_models_changed();
        true
    }
    pub(super) fn consent(&mut self, answer: koru_ui::confirm::Outcome) -> bool {
        use koru_ui::confirm::Outcome;
        if answer != Outcome::Keep && self.voice.consent.take().is_some() {
            self.voice
                .pending
                .push_back(koru_workspace_host::PaneRequest::VoiceConsent(
                    answer == Outcome::Confirm,
                ));
            if answer != Outcome::Confirm {
                self.voice.download = None;
            }
        }
        true
    }
    pub(super) fn transfer(&mut self, download: Option<koru_ai_ui::DictationDownload>) -> bool {
        let id = if download.is_none() {
            self.voice.download.take()
        } else {
            self.voice.download
        };
        id.and_then(|id| self.visits.get_mut(&id))
            .and_then(Visit::conversation_mut)
            .is_some_and(|v| v.set_dictation_download(download))
    }
}
