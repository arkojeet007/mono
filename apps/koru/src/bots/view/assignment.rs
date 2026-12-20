// SPDX-License-Identifier: MPL-2.0

//! The Bot tab owns focus and layout. Source checks and all writes stay
//! with the window's observer and the host's serial writer.
use super::*;
use koru_ai_core::bots::references::ReferenceStatus;
use koru_workspace_host::runpill::AssignmentPill;
use std::sync::Arc;

pub(super) const NOTICE: Key = Key::surface(SURFACE, "assignment-origin");
const OPEN: Key = Key::surface(SURFACE, "assignment-open");
const LINK: Key = Key::surface(SURFACE, "assignment-link");
const RETRY: Key = Key::surface(SURFACE, "assignment-retry");
pub(super) const BUTTONS: [Key; 3] = [OPEN, LINK, RETRY];

/// Only an assigned conversation needs this storage. Keep its identity
/// while rechecking a source, even when the bar is temporarily absent.
pub(super) struct State {
    thread: ChatId,
    header: Option<Header>,
    request: Option<Request>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    pub thread: ChatId,
    pub title: Arc<str>,
    pub notice: Option<Words>,
    pub source: Option<AssignmentPill>,
    pub repair: bool,
    pub retry: Option<(ReferenceStatus, uuid::Uuid)>,
}

pub(crate) enum Request {
    Open(AssignmentPill),
    Repair(AssignmentPill),
}

impl Header {
    /// The detached host is read-only with respect to the source.
    /// Reuse the authorized directory row, leaving repair to the editor.
    pub(crate) fn from_thread(
        row: &koru_ai_core::bots::threads::Row,
        workspace: uuid::Uuid,
    ) -> Option<Self> {
        let origin = row
            .origin
            .as_ref()
            .filter(|o| o.workspace_id == workspace)?;
        let source = origin
            .document_id
            .zip(origin.node_id)
            .and_then(|(document, node)| {
                row.page_name.as_ref().map(|_| AssignmentPill {
                    thread: row.thread,
                    workspace: koru_core::WorkspaceId::from_uuid(workspace),
                    document: koru_core::DocumentId::from_uuid(document),
                    node: koru_core::NodeId::from_uuid(node),
                    label: String::new(),
                    remove: None,
                })
            });
        Some(Self {
            thread: ChatId::from_uuid(row.thread),
            title: Arc::from(row.page_name.as_deref().unwrap_or(&origin.title_snapshot)),
            notice: None,
            source,
            repair: false,
            retry: None,
        })
    }

    pub(super) fn display_key(&self) -> (&str, Option<usize>, bool, bool, bool) {
        (
            &self.title,
            self.notice.map(|k| k as usize),
            self.source.is_some(),
            self.repair,
            self.retry.is_some(),
        )
    }

    pub(super) fn words(&self, lang: Lang) -> String {
        match self.notice {
            Some(key) if self.title.is_empty() => t(lang, key).into(),
            Some(key) => format!("{} · {}", t(lang, key), self.title),
            None => self.title.to_string(),
        }
    }

    fn button(&self, key: Key) -> Option<Words> {
        match key {
            OPEN if self.source.is_some() && !self.repair => Some(Words::AssignmentOriginOpen),
            LINK if self.source.is_some() && self.repair => Some(Words::AssignmentOriginRepair),
            RETRY if self.retry.is_some() => Some(Words::BotsRetry),
            _ => None,
        }
    }
}

impl BotView {
    /// Keep the classification while the source is being rechecked or the
    /// settings are covering it. A different conversation never inherits it.
    pub(crate) fn assignment_hidden(&self, active: bool) -> bool {
        self.assignment
            .as_ref()
            .is_some_and(|a| a.thread == self.chat)
            && (!active || !self.conversation_visible() || !self.shows_conversation())
    }

    /// Called on every visible maintenance pass. Avoid building tab titles
    /// or polling behind the conversation list, settings or Trash.
    pub(crate) fn assignment_thread_to_observe(&self) -> Option<uuid::Uuid> {
        (self.facts.as_ref()?.main_chat != self.chat
            && self.shows_conversation()
            && !self.form_open()
            && !self.list_covers())
        .then_some(self.chat.as_uuid())
    }

    pub(crate) fn assignment_title(&self, title: &str) -> Arc<str> {
        self.assignment
            .as_ref()
            .and_then(|state| state.header.as_ref())
            .filter(|h| h.title.as_ref() == title)
            .map_or_else(|| Arc::from(title), |h| h.title.clone())
    }

    pub(crate) fn set_assignment_header(&mut self, header: Option<Header>) -> bool {
        let header = header.filter(|h| h.thread == self.chat);
        if self.assignment.as_ref().and_then(|a| a.header.as_ref()) == header.as_ref() {
            return false;
        }
        if self.focus.is_some_and(|key| {
            BUTTONS.contains(&key) && header.as_ref().and_then(|h| h.button(key)).is_none()
        }) {
            self.focus = None;
        }
        let state = self.assignment.get_or_insert_with(|| {
            Box::new(State {
                thread: self.chat,
                header: None,
                request: None,
            })
        });
        if let Some(h) = &header {
            state.thread = h.thread;
        }
        state.header = header;
        true
    }

    pub(super) fn assignment_header(&self) -> Option<&Header> {
        self.assignment.as_ref()?.header.as_ref().filter(|h| {
            h.thread == self.chat
                && !self.form_open()
                && !self.list_covers()
                && self.conversation_live()
        })
    }

    pub(super) fn origin_bar(
        &self,
        engine: &mut koru_draw::text::TextEngine,
        header: &Header,
    ) -> El {
        let mut bar = col("Assignment origin")
            .id(HEADER)
            .pad_x(alias::NAV_PAD)
            .pad_top(Space::S2)
            .gap(Space::S1);
        let mut pieces = vec![self.name_chip()];
        let source = header.button(OPEN).is_some();
        if source {
            let title = self
                .conversations
                .activity
                .get(&self.chat)
                .and_then(|r| r.page_name.as_deref())
                .unwrap_or(&header.title);
            let from = koru_i18n::fill(t(self.lang, Words::ThreadSource), &[title]);
            pieces.push(
                self.button(
                    engine,
                    "Assignment origin link",
                    OPEN,
                    from,
                    koru_ui::button::ActionStyle::Ghost,
                    false,
                )
                .max_w(koru_draw::theme::Metric::new("THREAD_FROM_WIDTH", 240.)),
            );
        }
        if self.lang.is_rtl() {
            pieces.reverse();
        }
        bar = bar.child(
            row("Assigned thread")
                .items_center()
                .gap(Space::S1)
                .children(pieces),
        );
        let words = header.words(self.lang);
        if !source && !words.is_empty() {
            bar = bar.child(
                text(words)
                    .named("Assignment source")
                    .id(NOTICE)
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .truncate(),
            );
        }
        let mut actions = row("Assignment actions").items_center().gap(Space::S2);
        let mut any = false;
        for key in BUTTONS {
            if key == OPEN {
                continue;
            }
            if let Some(label) = header.button(key) {
                any = true;
                actions = actions.child(self.button(
                    engine,
                    "Assignment action",
                    key,
                    t(self.lang, label).into(),
                    koru_ui::button::ActionStyle::Secondary,
                    false,
                ));
            }
        }
        if any {
            bar = bar.child(actions);
        }
        bar.child(divider(Line::Divider))
    }

    pub(super) fn activate_assignment(&mut self, key: Key) -> bool {
        let Some(header) = self.assignment_header().filter(|h| h.button(key).is_some()) else {
            return false;
        };
        if key == RETRY {
            let Some((status, turn)) = header.retry else {
                return false;
            };
            let thread = header.thread;
            return self.conversation_mut().is_some_and(|view| {
                view.dictation_surface_mut()
                    .retry_assignment(thread, status, turn)
            });
        }
        let Some(source) = header.source.clone() else {
            return false;
        };
        let Some(state) = self.assignment.as_mut() else {
            return false;
        };
        state.request = Some(if key == LINK {
            Request::Repair(source)
        } else {
            Request::Open(source)
        });
        true
    }

    pub(crate) fn take_assignment_request(&mut self) -> Option<Request> {
        let request = self.assignment.as_mut()?.request.take()?;
        let (key, source) = match &request {
            Request::Open(pill) => (OPEN, pill),
            Request::Repair(pill) => (LINK, pill),
        };
        let current = self.assignment_header()?;
        (current.button(key).is_some() && current.source.as_ref() == Some(source))
            .then_some(request)
    }
}
