// SPDX-License-Identifier: MPL-2.0

//! A visible thread adds one target to the existing summary reader. Its
//! source uses the same generation, replica and durable watermark as an
//! editor on that page, including when the page has no open editor.
use super::*;
use crate::bots::view::assignment::{Header, Request};
use crate::mainview::chat_requests::{ChatHost, ChatRequest};
use crate::mainview::tab::TabView;
use koru_ai_core::bots::references::{LinkState, ReferenceTarget};
use koru_i18n::Key as Words;
use koru_workspace_host::runpill::AssignmentPill;

fn source(summary: &ReferenceSummary) -> Option<Key> {
    let origin = summary.origin.as_ref()?;
    Some((
        WorkspaceId::from_uuid(origin.workspace_id),
        DocumentId::from_uuid(origin.document_id?),
    ))
}

impl Observer {
    pub(super) fn header_key(&self) -> Option<Key> {
        self.header.as_ref().and_then(source)
    }

    pub(super) fn receive_header(&mut self, items: &[ReferenceSummary], reconnect: bool) {
        let Some(thread) = self.header_thread else {
            return;
        };
        let summary = items.iter().find(|s|
            matches!(s.target, ReferenceTarget::Conversation { thread: id } if id.as_uuid() == thread)
        );
        let Some(summary) = summary else {
            // Keep a previously known assignment's identity for an honest
            // unavailable notice. Never use stale facts to authorize a write.
            if self.status_failure.is_none() {
                self.header = None;
            }
            return;
        };
        if summary.origin.is_none() {
            self.header = None;
            // A pre-assignment conversation needs neither source checks nor
            // another assignment read until the next activation.
            self.paused = true;
            self.poll = None;
            return;
        }
        if let Some(key) = source(summary)
            && (reconnect
                || self.header.as_ref().is_none_or(|old| {
                    old.origin != summary.origin || old.link_state != summary.link_state
                }))
        {
            self.documents.entry(key).or_default().discover();
        }
        self.header = Some(summary.clone());
    }

    pub(in crate::mainview) fn written(
        &mut self,
        workspace: WorkspaceId,
        document: DocumentId,
        thread: Uuid,
        result: Result<(), koru_store_core::Code>,
    ) {
        self.writing.remove(&thread);
        if let Err(code) = result {
            if self.header_thread == Some(thread) {
                self.write_failure = Some(match code {
                    koru_store_core::Code::Forbidden | koru_store_core::Code::Unauthenticated => {
                        Words::AssignmentOriginDenied
                    }
                    _ => Words::AssignmentOriginFailed,
                });
            }
            // A timed-out write may have reached Store. Check once, but
            // never retry a CRDT edit on the basis of a notification.
            if self.header_key() == Some((workspace, document)) {
                self.documents
                    .entry((workspace, document))
                    .or_default()
                    .discover();
                self.refresh();
            }
        } else {
            if self.header_thread == Some(thread) {
                self.write_failure = None;
            }
            self.committed(workspace, document, thread);
        }
    }

    pub(super) fn header_view(&self, view: &crate::bots::BotView) -> Option<Header> {
        let summary = self.header.as_ref()?;
        let thread = summary.target.thread();
        if thread != view.chat_id() || self.header_thread != Some(thread.as_uuid()) {
            return None;
        }
        let origin = summary.origin.as_ref()?;
        let mut header = Header {
            thread,
            title: view.assignment_title(&origin.title_snapshot),
            source: None,
            notice: None,
            repair: false,
            retry: None,
        };
        if let Some(error) = self.status_failure {
            header.notice = Some(notice(error));
            return Some(header);
        }
        header.retry = view
            .conversation()
            .and_then(|v| {
                v.dictation_surface()
                    .assignment_retry(thread, summary.status)
            })
            .map(|turn| (summary.status, turn));
        let Some((workspace, document)) = source(summary) else {
            header.notice = Some(Words::AssignmentOriginUnavailable);
            return Some(header);
        };
        let Some(doc) = self.documents.get(&(workspace, document)) else {
            header.notice = Some(Words::AssignLoading);
            return Some(header);
        };
        let id = thread.as_uuid();
        if self.writing.contains(&id) || doc.in_flight || doc.pending {
            header.notice = Some(Words::AssignLoading);
        } else if let Some(error) = doc.failure {
            header.notice = Some(notice(error));
        } else if !doc.ready
            || doc.replica.origins.get(&id) != Some(&origin.node_id.map(NodeId::from_uuid))
        {
            header.notice = Some(Words::AssignmentOriginUnavailable);
        } else if let Some(Some(node)) = doc.replica.nodes.get(&id) {
            let Some(present) = doc.replica.reported(id) else {
                header.notice = Some(Words::AssignmentOriginUnavailable);
                return Some(header);
            };
            header.source = Some(AssignmentPill {
                remove: None,
                workspace,
                document,
                node: *node,
                thread: id,
                // Materialize the authored fallback only on an explicit edit.
                label: String::new(),
            });
            if !present {
                header.repair = true;
                header.notice = self.write_failure.or(Some(match summary.link_state {
                    Some(LinkState::Pending) => Words::AssignmentOriginPending,
                    _ => Words::AssignmentOriginUnlinked,
                }));
            }
        } else {
            header.notice = Some(Words::AssignmentOriginRemoved);
        }
        Some(header)
    }
}

fn notice(error: Failure) -> Words {
    match error {
        Failure::Removed => Words::AssignmentOriginRemoved,
        Failure::Denied => Words::AssignmentOriginDenied,
        Failure::Unavailable | Failure::Offline => Words::AssignmentOriginUnavailable,
    }
}

impl MainView {
    pub(super) fn update_assignment_header(&mut self) -> bool {
        let TabView::Bot(view) = &self.tabs().active_tab().view else {
            return false;
        };
        let mut header = self.assignment_observer.header_view(view);
        if let Some(h) = header.as_mut()
            && let Some(source) = &h.source
            && let Some(name) = self
                .entity_titles
                .get(&source.document.to_storage())
                .filter(|name| !name.trim().is_empty())
        {
            h.title = view.assignment_title(name);
        }
        let TabView::Bot(view) = self.active_view() else {
            return false;
        };
        view.set_assignment_header(header)
    }

    pub(in crate::mainview) fn drain_assignment_origin(&mut self) -> bool {
        let TabView::Bot(view) = self.active_view() else {
            return false;
        };
        match view.take_assignment_request() {
            Some(Request::Open(source)) => {
                self.handle_chat_request(ChatRequest::Page(koru_editor::trigger::DocumentTarget {
                    document: source.document,
                    node: Some(source.node),
                }))
            }
            Some(Request::Repair(mut source)) => {
                let observer = &mut self.assignment_observer;
                if observer.header_thread != Some(source.thread)
                    || observer.header_key() != Some((source.workspace, source.document))
                    || !observer.writing.insert(source.thread)
                {
                    return false;
                }
                observer.write_failure = None;
                if let Some(bot) = observer
                    .header
                    .as_ref()
                    .and_then(|s| s.participants.first())
                {
                    source.label = format!("@{}", bot.name);
                }
                self.pending_assignment_pills.push(source);
                self.update_assignment_header();
                true
            }
            None => false,
        }
    }
}
