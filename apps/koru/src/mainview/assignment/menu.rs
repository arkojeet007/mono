// SPDX-License-Identifier: MPL-2.0

//! The host owns both menus. Keep identity, including the occurrence's
//! attribute, through keyboard navigation, native publication and activation.
use super::{MainView, Pending, background, poll, work};
use crate::mainview::{MenuAction, MenuAnchor, MenuSubject, OpenWhere, TabView, ToastPayload};
use koru_ai_core::{
    ChatId,
    bots::references::{ReferenceStatus, ReferenceSummary, RoomInfo},
};
use koru_api_client::bot_threads::{ActiveTurn, Command, Response, Turn};
use koru_core::{AttrId, DocumentId, NodeId, WorkspaceDoc, WorkspaceId};
use koru_editor::Editing;
use koru_i18n::{Key, t};
use koru_workspace_host::runpill::AssignmentPill;
use std::{borrow::Cow, cell::RefCell, time::Instant};
use uuid::Uuid;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verb {
    Open,
    Tab,
    Artifact,
    FollowUp,
    Stop,
    Copy,
    RemoveParagraph,
    RemoveDocument,
    RemoveTask,
}

thread_local! {
    // Same snapshot convention as the Run result menu. The dispatch also
    // checks that the primary artifact has not changed while this was up.
    static PRIMARY: RefCell<String> = const { RefCell::new(String::new()) };
}

impl Verb {
    pub(crate) fn label(self) -> Cow<'static, str> {
        let lang = crate::format::lang();
        let key = match self {
            Self::Open => Key::AssignOpenThread,
            Self::Tab => Key::AssignOpenTab,
            Self::Artifact => {
                return Cow::Owned(PRIMARY.with(|title| {
                    t(lang, Key::AssignOpenArtifact).replace("{title}", &title.borrow())
                }));
            }
            Self::FollowUp => Key::AssignFollowUp,
            Self::Stop => Key::AssignStopWork,
            Self::Copy => Key::AssignCopyThread,
            Self::RemoveParagraph => Key::AssignRemoveParagraph,
            Self::RemoveDocument => Key::AssignRemoveDocument,
            Self::RemoveTask => Key::AssignRemoveTask,
        };
        Cow::Borrowed(t(lang, key))
    }

    pub(crate) fn icon(self) -> char {
        use koru_draw::icons;
        match self {
            Self::Open => icons::PANEL_RIGHT,
            Self::Tab => icons::TABS,
            Self::Artifact => icons::FILE,
            Self::FollowUp => icons::CHAT_CIRCLE,
            Self::Stop => icons::STOP,
            Self::Copy => icons::LINK,
            _ => icons::TRASH,
        }
    }

    pub(crate) fn destructive(self) -> bool {
        matches!(
            self,
            Self::Stop | Self::RemoveTask | Self::RemoveParagraph | Self::RemoveDocument
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    workspace: WorkspaceId,
    document: DocumentId,
    node: NodeId,
    attr: Option<AttrId>,
    thread: Uuid,
    projected: bool,
    remove: Verb,
    artifact: Option<Uuid>,
    active: Option<i64>,
    opened_at_ms: i64,
}

impl Target {
    fn project(&mut self, summary: Option<&ReferenceSummary>) {
        self.artifact = summary
            .and_then(|s| s.primary_artifact.as_ref())
            .map(|a| a.id);
        self.active = summary
            .filter(|s| {
                matches!(
                    s.status,
                    ReferenceStatus::Working | ReferenceStatus::NeedsYou
                )
            })
            .map(|s| s.updated_at_ms);
    }

    fn items(self) -> Vec<MenuAction> {
        use MenuAction::{Assignment as A, Divider};
        use Verb::*;
        let mut items = vec![A(Open), A(Tab)];
        if self.artifact.is_some() {
            items.push(A(Artifact));
        }
        items.push(A(FollowUp));
        if self.active.is_some() {
            items.push(A(Stop));
        }
        items.extend([Divider, MenuAction::ViewMetrics, A(Copy), A(self.remove)]);
        items
    }
}

#[derive(Default)]
pub(in crate::mainview) struct Actions {
    remove: Option<Target>,
    stopping: Pending<()>,
}

impl Actions {
    pub(in crate::mainview) fn pending(&self) -> bool {
        self.remove.is_some() || self.stopping.is_some()
    }
}

fn stop_target(turns: &[ActiveTurn], waiting: u64, opened_at_ms: i64) -> Result<Turn, Key> {
    let turn = turns
        .iter()
        .filter(|a| matches!(a.state.as_str(), "running" | "needs_you"))
        .max_by_key(|a| a.created_at_ms)
        .ok_or(if waiting > 0 {
            Key::AssignStopWaiting
        } else {
            Key::AssignUnavailable
        })?;
    // The summary's updated_at_ms tracks thread metadata and can predate
    // worker claim. The menu gesture itself bounds the targeted generation.
    if turn.created_at_ms > opened_at_ms {
        return Err(Key::AssignUnavailable);
    }
    Ok(Turn {
        id: turn.id,
        generation: turn.generation,
        worker: turn.worker.ok_or(Key::AssignUnavailable)?,
        session: turn.session.ok_or(Key::AssignUnavailable)?,
    })
}

/// A Room owns the whole chain. A waiting person message is not a Room
/// stop target, and a new speaker must never inherit a stale menu gesture.
fn room_stop(
    id: Uuid,
    thread: ChatId,
    room: &RoomInfo,
    turns: &[ActiveTurn],
    opened_at_ms: i64,
    updated_at_ms: i64,
) -> Result<Command, Key> {
    if updated_at_ms > opened_at_ms {
        return Err(Key::AssignUnavailable);
    }
    let target = match turns
        .iter()
        .filter(|t| matches!(t.state.as_str(), "running" | "needs_you" | "parked"))
        .max_by_key(|t| t.created_at_ms)
    {
        Some(turn) if turn.created_at_ms > opened_at_ms => return Err(Key::AssignUnavailable),
        Some(turn) => turn.id,
        None => room
            .pause_target
            .or(room.queue_target)
            .ok_or(Key::AssignStopWaiting)?,
    };
    Ok(Command::StopRoom { id, thread, target })
}

impl MainView {
    pub(in crate::mainview) fn assignment_document_root(
        &self,
        document: DocumentId,
    ) -> Option<NodeId> {
        let tab = self.tabs().active_tab();
        let TabView::Leaf(leaf) = &tab.view else {
            return None;
        };
        (tab.edits() == Some(document) && !leaf.view().read_only).then_some(leaf.body().root)?
    }

    pub(in crate::mainview) fn begin_document_assignment(
        &mut self,
        document: DocumentId,
        title: String,
    ) -> bool {
        let Some(root) = self.assignment_document_root(document) else {
            return false;
        };
        if !self.begin_assignment(document, root, title, None, false) {
            return false;
        }
        // The authored pill belongs on the title. The engine identifies the
        // whole document independently of its local title node's identity.
        let modal = self.assignments.modal.as_mut().expect("new assignment");
        modal.draft.entity.entity_kind = "document".into();
        modal.draft.entity.node_id = None;
        true
    }

    fn assignment_pill_target(&self, point: Option<(f32, f32)>) -> Option<(Target, (f32, f32))> {
        let tab = self.tabs().active_tab();
        let note = tab
            .view
            .tasks()
            .and_then(|t| t.assignment_note())
            .filter(|(_, band, _, focused)| point.map_or(*focused, |(x, y)| band.contains(x, y)));
        let (workspace, document, node, attr, thread, projected, remove, at) = match &tab.view {
            TabView::Tasks(tasks) if note.is_none() => {
                let (row, i, at) = tasks.assignment_menu_target(point)?;
                (
                    row.workspace,
                    row.document,
                    row.node,
                    row.assignment_attrs.get(i).copied().flatten(),
                    row.assignments.get(i)?.0,
                    true,
                    Verb::RemoveTask,
                    at,
                )
            }
            TabView::Leaf(_) | TabView::Tasks(_) => {
                let (leaf, (ox, oy)) = if let Some((leaf, _, offset, _)) = note {
                    (leaf, offset)
                } else {
                    (self.active_editing_leaf_ref()?, (0., 0.))
                };
                if leaf.menu_open() {
                    return None;
                }
                let local = point.map(|(x, y)| (x - ox, y - oy));
                let (node, attr, thread, (x, y)) = leaf.assignment_menu_target(local)?;
                let row = leaf.body().row(node)?;
                let remove = if row.task.is_some() || row.is_task() {
                    Verb::RemoveTask
                } else if leaf.body().root == Some(node) {
                    Verb::RemoveDocument
                } else {
                    Verb::RemoveParagraph
                };
                (
                    self.assignment_home()?,
                    tab.edits()?,
                    node,
                    (!leaf.view().read_only).then_some(attr),
                    thread,
                    false,
                    remove,
                    (x + ox, y + oy),
                )
            }
            _ => return None,
        };
        let mut target = Target {
            workspace,
            document,
            node,
            attr,
            thread,
            projected,
            remove,
            artifact: None,
            active: None,
            opened_at_ms: chrono::Utc::now().timestamp_millis(),
        };
        target.project(self.assignment_summary(thread));
        Some((target, at))
    }

    pub(in crate::mainview) fn open_assignment_menu(&mut self, point: Option<(f32, f32)>) -> bool {
        if !crate::bots::shown() {
            return false;
        }
        let Some((target, at)) = self.assignment_pill_target(point) else {
            return false;
        };
        let title = self
            .assignment_primary_title(target.thread)
            .unwrap_or_default();
        PRIMARY.with(|cell| *cell.borrow_mut() = title);
        let pane = self.focused_view_rect();
        self.open_subject_menu_hung(
            MenuSubject::Assignment(target),
            target.items(),
            (at.0 + pane.x, at.1 + pane.y),
            MenuAnchor::Cursor,
        )
    }

    pub(in crate::mainview) fn assignment_action_enabled(
        &self,
        target: Target,
        action: MenuAction,
    ) -> bool {
        if action == MenuAction::ViewMetrics {
            return self.current_workspace() == Some(target.workspace);
        }
        let MenuAction::Assignment(verb) = action else {
            return false;
        };
        match verb {
            Verb::Artifact => {
                target.artifact.is_some()
                    && target.artifact
                        == self
                            .assignment_summary(target.thread)
                            .and_then(|s| s.primary_artifact.as_ref())
                            .map(|a| a.id)
            }
            Verb::Stop => {
                self.assignment_actions.stopping.is_none()
                    && self.assignment_summary(target.thread).is_some_and(|s| {
                        Some(s.updated_at_ms) == target.active
                            && matches!(
                                s.status,
                                ReferenceStatus::Working | ReferenceStatus::NeedsYou
                            )
                    })
            }
            Verb::Open | Verb::Tab | Verb::FollowUp | Verb::Copy => true,
            _ => {
                target.remove == verb
                    && target.attr.is_some()
                    && self.assignment_actions.remove.is_none()
            }
        }
    }

    pub(in crate::mainview) fn run_assignment_menu(
        &mut self,
        target: Target,
        action: MenuAction,
    ) -> bool {
        if !self.assignment_action_enabled(target, action) {
            return false;
        }
        let thread = ChatId::from_uuid(target.thread);
        if action == MenuAction::ViewMetrics {
            return self.open_metrics(koru_ai_core::bots::MetricsScope::Thread(thread));
        }
        let MenuAction::Assignment(verb) = action else {
            return false;
        };
        match verb {
            Verb::Open => self.open_assignment_pane(thread),
            // Retained Rooms have no Bot tab to promote. The pane resolves
            // the authorized Room history without inventing a Bot identity.
            Verb::Tab
                if self.assignment_summary(target.thread).is_some_and(|s| {
                    !s.participants.is_empty()
                        && !s.participants.iter().any(|b| b.active && !b.deleted)
                }) =>
            {
                self.open_assignment_pane(thread)
            }
            Verb::Tab
                if self.assignment_slot.mounted()
                    && self.assignment_slot.thread() == Some(target.thread) =>
            {
                self.finish_assignment_pane(true)
            }
            Verb::Tab => self.open_assignment_thread(target.thread, OpenWhere::NewTab),
            Verb::Artifact => self.open_assignment_artifact(target.thread),
            Verb::FollowUp => self.assignment_pane_follow_up(thread),
            Verb::Stop => {
                let job = background(move |client| {
                    let call = |command| {
                        client
                            .ai()
                            .bot_thread(&command)
                            .map_err(|e| work::failure(&e.code))
                    };
                    let Response::Read { snapshot } = call(Command::Read { thread })? else {
                        return Err(Key::AssignUnavailable);
                    };
                    if snapshot.conversation.chat.id != thread {
                        return Err(Key::AssignUnavailable);
                    }
                    let id = Uuid::new_v4();
                    let command = if let Some(room) = &snapshot.room {
                        room_stop(
                            id,
                            thread,
                            room,
                            &snapshot.turns,
                            target.opened_at_ms,
                            snapshot.conversation.chat.updated_at.millis(),
                        )?
                    } else {
                        Command::Stop {
                            id,
                            turn: stop_target(
                                &snapshot.turns,
                                snapshot.waiting_messages,
                                target.opened_at_ms,
                            )?,
                        }
                    };
                    match call(command)? {
                        Response::Stopped { request, .. } if request == id => Ok(()),
                        _ => Err(Key::AssignUnavailable),
                    }
                });
                self.assignment_actions.stopping = job;
                true
            }
            Verb::Copy => {
                koru_editor::clipboard::put_system_text(&koru_link::chat_link(target.thread, None))
            }
            _ if target.projected => {
                self.pending_assignment_pills.push(AssignmentPill {
                    remove: target.attr,
                    workspace: target.workspace,
                    document: target.document,
                    node: target.node,
                    thread: target.thread,
                    label: String::new(),
                });
                true
            }
            _ => {
                self.assignment_actions.remove = Some(target);
                true
            }
        }
    }

    pub(in crate::mainview) fn maintain_assignment_actions(
        &mut self,
        ws: &mut WorkspaceDoc,
    ) -> bool {
        let mut changed = false;
        if let Some(target) = self.assignment_actions.remove.take()
            && self.tabs().active_tab().edits() == Some(target.document)
            && self.assignment_home() == Some(target.workspace)
            && let Some(attr) = target.attr
        {
            let (view, doc) = self.tabs_mut().active_mut().doc(ws);
            let leaf = match view {
                TabView::Leaf(leaf) => Some(leaf),
                TabView::Tasks(tasks) => tasks.body_leaf_mut(),
                _ => None,
            };
            if let Some(leaf) = leaf {
                changed = leaf.remove_assignment_pill(doc, target.node, attr, target.thread);
            }
            if changed {
                self.adopt_siblings(ws);
            }
        }
        if let Some(result) = poll(&mut self.assignment_actions.stopping) {
            if let Err(key) = result {
                self.toast = Some((
                    koru_ui::Toast::new(
                        t(crate::format::lang(), key).to_string(),
                        None,
                        Instant::now(),
                    ),
                    ToastPayload::None,
                ));
            }
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests;
