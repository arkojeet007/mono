// SPDX-License-Identifier: MPL-2.0
//! New room belongs to the chat list, including the detached host. The
//! worker gets one immutable request and exactly one return address.
mod panel;
#[cfg(test)]
mod tests;

use super::*;
use koru_ai_core::ChatId;
use koru_api_client::bot_threads::Command as Thread;
use koru_ui::text_input::TextInput;
use std::{
    rc::Rc,
    sync::mpsc::{self, Receiver, TryRecvError},
};
use uuid::Uuid;

const ROOM: &str = "new-room";
const ROOT: Key = Key::surface(ROOM, "form");
const TITLE: Key = Key::surface(ROOM, "topic");
const SEARCH: Key = Key::surface(ROOM, "search");
const LEAD: Key = Key::surface(ROOM, "lead");
const CLOSE: Key = Key::surface(ROOM, "close");
const CANCEL: Key = Key::surface(ROOM, "cancel");
const CREATE: Key = Key::surface(ROOM, "create");
const BODY: Key = Key::surface(ROOM, "body");
const NOTICE: Key = Key::surface(ROOM, "notice");

#[derive(Clone, PartialEq)]
struct Choice {
    kind: koru_chats_ui::inbox::Kind,
    id: BotId,
    name: String,
    avatar: u8,
}
impl Choice {
    fn key(&self, choosing_lead: bool) -> Key {
        Key::model(
            self.id.as_uuid().as_u128(),
            if choosing_lead {
                "lead-bot"
            } else {
                "member-bot"
            },
        )
    }
}

#[derive(Clone)]
struct Request {
    id: Uuid,
    workspace: Uuid,
    title: String,
    bots: Vec<BotId>,
    lead: BotId,
}
impl Request {
    fn command(&self) -> Thread {
        Thread::CreateRoom {
            id: self.id,
            workspace: self.workspace,
            title: self.title.clone(),
            bots: self.bots.clone(),
            lead: Some(self.lead),
        }
    }
}

pub(crate) struct RoomForm {
    lang: Lang,
    workspace: WorkspaceId,
    choices: Vec<Choice>,
    topic: Rc<RefCell<TextInput>>,
    search: Rc<RefCell<TextInput>>,
    selected: Vec<BotId>,
    lead: Option<BotId>,
    choosing_lead: bool,
    unavailable: bool,
    error: Option<Words>,
    // A lost reply could be a committed room. Retry can only resend the
    // identical command, even after the service or the roster changes.
    retry: Option<Request>,
    asked: bool,
    pending: Option<Receiver<Result<ChatId, Failure>>>,
    closed: bool,
    visit: Uuid,
    ime_owner: u64,
    focus: Key,
    hot: Option<Key>,
    reveal: bool,
    scroll: f32,
    thumb: Option<f32>,
    cache: TextCache,
    frame: Option<Frame>,
}

impl BotsRoster {
    pub(crate) fn offers_room(&self) -> bool {
        self.workspace.is_some()
            && !self.writes_blocked()
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.features.create_room)
    }

    pub(crate) fn room_candidates(
        &self,
        info: &koru_ai_core::bots::references::RoomInfo,
    ) -> Vec<(BotId, String)> {
        if !self.offers_room()
            || self.workspace.map(|w| w.as_uuid()) != Some(info.workspace_id)
            || info.participants.iter().filter(|m| !m.deleted).count() >= 8
        {
            return Vec::new();
        }
        self.room_choices()
            .into_iter()
            .filter(|b| {
                !info
                    .participants
                    .iter()
                    .any(|m| !m.deleted && m.bot_id == b.id.as_uuid())
            })
            .map(|b| (b.id, b.name))
            .collect()
    }
    fn room_choices(&self) -> Vec<Choice> {
        self.bots
            .iter()
            .filter(|b| {
                !b.archived
                    && (Some(b.home) == self.workspace
                        || (b.global() && self.snapshot.as_ref().is_some_and(|s| s.features.scope)))
            })
            .map(|b| Choice {
                kind: koru_chats_ui::inbox::Kind::Bots,
                id: b.id,
                name: b.display_name(self.lang),
                avatar: b.avatar,
            })
            .collect()
    }

    pub(crate) fn can_start_room_with(&self, bots: &[BotId]) -> bool {
        if !self.offers_room() || self.room_form().is_some() {
            return false;
        }
        if self.inbox.form.as_ref().is_some_and(|f| f.held()) {
            return false;
        }
        let choices = self.room_choices();
        let mut count = 0usize;
        let mut seen = std::collections::HashSet::new();
        for id in bots {
            if seen.insert(*id) && choices.iter().any(|b| b.id == *id) {
                count += 1;
            }
        }
        count >= 2
    }

    pub(crate) fn begin_room_with(&mut self, bots: &[BotId]) -> bool {
        if !self.can_start_room_with(bots) {
            return false;
        }
        let Some(workspace) = self.workspace else {
            return false;
        };
        let choices = self.room_choices();
        let mut selected = Vec::new();
        for id in bots {
            if selected.len() >= 8 {
                break;
            }
            if !selected.contains(id) && choices.iter().any(|b| b.id == *id) {
                selected.push(*id);
            }
        }
        if selected.len() < 2 {
            return false;
        }
        self.clear_multi_selection();
        self.cancel_drag();
        self.focus = Some(if self.compact { inbox::ALL } else { inbox::ADD });
        self.reveal_owed = true;
        let mut form = RoomForm::new(workspace, self.lang, choices);
        form.lead = selected.first().copied();
        form.selected = selected;
        form.invalidate();
        self.inbox.form = Some(Box::new(form));
        true
    }

    pub(super) fn begin_room(&mut self) -> bool {
        if !self.offers_room() || self.inbox.rail.get() || self.room_form().is_some() {
            return false;
        }
        let Some(workspace) = self.workspace else {
            return false;
        };
        self.cancel_drag();
        self.focus = Some(if self.compact { inbox::ALL } else { inbox::ADD });
        self.reveal_owed = true;
        if let Some(form) = self.inbox.form.as_mut().filter(|f| f.held()) {
            form.closed = false;
            form.set_lang(self.lang);
            form.invalidate();
        } else {
            self.inbox.form = Some(Box::new(RoomForm::new(
                workspace,
                self.lang,
                self.room_choices(),
            )));
        }
        true
    }

    pub(crate) fn room_form(&self) -> Option<&RoomForm> {
        self.inbox.form.as_deref().filter(|f| !f.closed)
    }

    pub(crate) fn room_form_mut(&mut self) -> Option<&mut RoomForm> {
        self.inbox.form.as_deref_mut().filter(|f| !f.closed)
    }

    pub(super) fn room_pending(&self) -> bool {
        self.inbox.form.as_ref().is_some_and(|f| f.busy())
    }

    pub(super) fn park_room(&mut self) {
        if let Some(form) = self.inbox.form.as_mut() {
            if form.held() {
                form.closed = true;
            } else {
                self.inbox.form = None;
            }
        }
        self.inbox.created = None;
    }

    pub(super) fn sync_room_form(&mut self) {
        if self.inbox.form.is_none() {
            return;
        }
        let available = self.offers_room();
        let choices = self.room_choices();
        if let Some(form) = self.inbox.form.as_mut() {
            form.sync(available, choices);
        }
    }

    pub(super) fn maintain_room_form(&mut self) -> bool {
        let available = self.offers_room();
        let Some(form) = self.inbox.form.as_mut() else {
            return false;
        };
        let mut changed = false;
        if std::mem::take(&mut form.asked) {
            changed = true;
            form.dispatch(self.link.as_ref(), available);
        }
        if let Some(answer) = form.poll() {
            changed = true;
            match answer {
                Ok(chat) => {
                    if !form.closed {
                        self.inbox.created = Some(chat);
                    }
                    self.inbox.form = None;
                    if let Some(listener) = &self.listener {
                        listener.refresh();
                    }
                    return true;
                }
                Err(failure) => form.failed(failure),
            }
        }
        if form.closed && !form.held() {
            self.inbox.form = None;
            changed = true;
        }
        changed
    }
}

impl RoomForm {
    fn new(workspace: WorkspaceId, lang: Lang, choices: Vec<Choice>) -> Self {
        let field = || {
            Rc::new(RefCell::new(crate::input_engine::with(|e| {
                TextInput::new(e, koru_draw::theme::role::row())
            })))
        };
        Self {
            lang,
            workspace,
            choices,
            topic: field(),
            search: field(),
            selected: vec![],
            lead: None,
            choosing_lead: false,
            unavailable: false,
            error: None,
            retry: None,
            asked: false,
            pending: None,
            closed: false,
            visit: Uuid::new_v4(),
            ime_owner: Uuid::new_v4().as_u64_pair().0,
            focus: TITLE,
            hot: None,
            reveal: true,
            scroll: 0.,
            thumb: None,
            cache: Default::default(),
            frame: None,
        }
    }

    fn invalidate(&mut self) {
        self.ime_owner = Uuid::new_v4().as_u64_pair().0;
        self.visit = Uuid::new_v4();
        self.frame = None;
        self.hot = None;
        self.thumb = None;
        self.reveal = true;
    }

    pub(super) fn set_lang(&mut self, lang: Lang) {
        if lang != self.lang {
            self.lang = lang;
            self.invalidate();
        }
    }

    #[cfg(test)]
    pub(crate) fn selected_bots(&self) -> &[BotId] {
        &self.selected
    }

    #[cfg(test)]
    pub(crate) fn lead_bot(&self) -> Option<BotId> {
        self.lead
    }

    fn sync(&mut self, available: bool, choices: Vec<Choice>) {
        if self.unavailable == !available && self.choices == choices {
            return;
        }
        self.unavailable = !available;
        self.choices = choices;
        if !self.held() {
            let before = self.selected.len();
            self.selected
                .retain(|id| self.choices.iter().any(|b| b.id == *id));
            if self.selected.len() != before {
                self.repair_lead();
                self.error = Some(Words::RoomMemberGone);
            }
        }
        if self.locked()
            || self.choosing_lead
            || self.focus.object != ROOT.object
            || (self.focus == CREATE && !self.can_create())
        {
            self.choosing_lead = false;
            self.focus = if self.locked() { CLOSE } else { SEARCH };
        }
        self.invalidate();
    }

    fn repair_lead(&mut self) {
        if !self.lead.is_some_and(|id| self.selected.contains(&id)) {
            self.lead = self.selected.first().copied();
        }
    }

    fn busy(&self) -> bool {
        self.asked || self.pending.is_some()
    }
    fn held(&self) -> bool {
        self.busy() || self.retry.is_some()
    }
    fn locked(&self) -> bool {
        self.unavailable || self.held()
    }

    fn visible(&self) -> impl Iterator<Item = &Choice> {
        let query = self.search.borrow().raw_text().trim().to_lowercase();
        self.choices.iter().filter(move |b| {
            if self.choosing_lead {
                self.selected.contains(&b.id)
            } else {
                query.is_empty() || b.name.to_lowercase().contains(&query)
            }
        })
    }

    fn can_create(&self) -> bool {
        if self.unavailable || self.busy() || self.choosing_lead {
            return false;
        }
        let topic = self.topic.borrow();
        self.retry.is_some()
            || (!topic.raw_text().trim().is_empty()
                && topic.raw_text().chars().count() <= 256
                && (2..=8).contains(&self.selected.len())
                && self
                    .selected
                    .iter()
                    .all(|id| self.choices.iter().any(|b| b.id == *id))
                && self.lead.is_some_and(|lead| self.selected.contains(&lead)))
    }

    fn activate(&mut self, key: Key) -> bool {
        if self.closed {
            return false;
        }
        match key {
            CANCEL if self.choosing_lead => return self.activate(LEAD),
            CANCEL | CLOSE => self.closed = true,
            CREATE if self.can_create() => {
                self.asked = true;
                self.error = None;
                self.focus = CLOSE;
            }
            _ if self.locked() => return false,
            LEAD if !self.selected.is_empty() => {
                self.choosing_lead = !self.choosing_lead;
                self.focus = if self.choosing_lead {
                    self.choices
                        .iter()
                        .find(|b| Some(b.id) == self.lead)
                        .map_or(LEAD, |b| b.key(true))
                } else {
                    LEAD
                };
            }
            TITLE | SEARCH if !self.choosing_lead => self.focus = key,
            _ => {
                let Some(bot) = self
                    .visible()
                    .find(|b| b.key(self.choosing_lead) == key)
                    .map(|b| b.id)
                else {
                    return false;
                };
                if self.choosing_lead {
                    self.lead = Some(bot);
                    self.choosing_lead = false;
                    self.focus = LEAD;
                } else {
                    if self.selected.contains(&bot) {
                        self.selected.retain(|id| *id != bot);
                    } else if self.selected.len() < 8 {
                        self.selected.push(bot);
                    } else {
                        return false;
                    }
                    self.repair_lead();
                    self.focus = key;
                }
                self.error = None;
            }
        }
        self.invalidate();
        true
    }

    fn dispatch(&mut self, link: Option<&BotsLink>, available: bool) {
        if !available || !self.can_create() {
            self.error = Some(Words::RoomFailed);
            self.invalidate();
            return;
        }
        let request = self.retry.clone().unwrap_or_else(|| Request {
            id: Uuid::new_v4(),
            workspace: self.workspace.as_uuid(),
            title: self.topic.borrow().value(),
            bots: self.selected.clone(),
            lead: self.lead.expect("selected lead"),
        });
        let (reply, rx) = mpsc::sync_channel(1);
        if link.is_some_and(|link| {
            link.send(Command::Room {
                command: Box::new(request.command()),
                reply,
            })
        }) {
            self.pending = Some(rx);
            self.retry = Some(request);
        } else {
            self.error = Some(Words::AssignOffline);
        }
        self.invalidate();
    }

    fn poll(&mut self) -> Option<Result<ChatId, Failure>> {
        let answer = match self.pending.as_ref()?.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(Failure::Unanswered),
        };
        self.pending = None;
        Some(answer)
    }

    fn failed(&mut self, failure: Failure) {
        self.error = Some(if failure == Failure::Unanswered {
            Words::RoomUnknown
        } else {
            self.retry = None;
            self.selected
                .retain(|id| self.choices.iter().any(|b| b.id == *id));
            self.repair_lead();
            match Problem::from(failure) {
                Problem::Denied => Words::RoomDenied,
                Problem::Update => Words::BotsUpdateRequired,
                _ => Words::RoomFailed,
            }
        });
        self.focus = if self.can_create() { CREATE } else { CLOSE };
        self.invalidate();
    }
}
