// SPDX-License-Identifier: MPL-2.0

//! One handoff for a document gesture, a Tasks row and the inline picker.
//! Listing, draft attachment work and activation are separate operations.
//! Only a matching Accepted response authorizes writing the origin pill.

pub(super) mod chat;
pub(super) mod menu;
mod panel;
mod work;

use std::sync::mpsc::{self, Receiver, TryRecvError};

use super::MainView;
use koru_ai_core::bots::assignment::{EntityOrigin, SuppliedContextRef};
use koru_api_client::Client;
use koru_core::{DocumentId, NodeId, WorkspaceId};
use koru_draw::{geometry::Rect, theme};
use koru_editor::Editing;
use koru_editor::components::{
    Overlay,
    entity_picker::{ASSIGN_BOT, ExtraChoice, ExtraSection},
};
use koru_i18n::{Key, t};
use koru_ui::TextArea;
use koru_workspace_host::runpill::AssignmentPill;
use panel::{Action, Page};
use uuid::Uuid;
use work::{Bot, Draft, Job};

pub(super) fn room_bot_count(count: usize, lang: koru_i18n::Lang) -> String {
    koru_i18n::fill(t(lang, Key::AssignRoomBots), &[&count.to_string()])
}

type Pending<T> = Option<Receiver<Result<T, Key>>>;

fn background<T: Send + 'static>(
    run: impl FnOnce(Client) -> Result<T, Key> + Send + 'static,
) -> Pending<T> {
    let (tx, rx) = mpsc::sync_channel(1);
    if !cfg!(test) {
        let root = crate::search::gateway_root();
        let _ = std::thread::Builder::new()
            .name("bot-assignment".into())
            .spawn(move || {
                let result = crate::bots::link::connect_checked(root.as_deref())
                    .map_err(|e| match e.code {
                        koru_store_core::Code::Forbidden
                        | koru_store_core::Code::Unauthenticated => Key::AssignDenied,
                        _ => Key::AssignOffline,
                    })
                    .and_then(run);
                let _ = tx.send(result);
            });
    } else {
        let _ = tx.send(Err(Key::AssignOffline));
    }
    Some(rx)
}

fn poll<T>(pending: &mut Pending<T>) -> Option<Result<T, Key>> {
    let result = match pending.as_ref()?.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(Key::AssignUnavailable),
    };
    *pending = None;
    Some(result)
}

#[derive(Default)]
pub(super) struct Assignments {
    modal: Option<Composer>,
    scope: Option<WorkspaceId>,
    bots: Vec<Bot>,
    listing: Pending<Vec<Bot>>,
    error: Option<Key>,
    picker_open: bool,
    threads: Pending<Vec<ExtraChoice>>,
    requested_bot: String,
}

struct Composer {
    workspace: WorkspaceId,
    document: DocumentId,
    node: NodeId,
    anchor: (f32, f32),
    parent_menu: Option<(Rect, Rect)>,
    draft: Draft,
    pages: Vec<SuppliedContextRef>,
    input: TextArea,
    job: Pending<(Draft, Result<Option<Uuid>, Key>)>,
    submitting: bool,
    error: Option<Key>,
    page: Page,
    focus: Action,
    offset: usize,
    thumb: Option<f32>,
    bounds: Option<Rect>,
    hits: Vec<(Action, Rect)>,
}

impl Assignments {
    pub(super) fn open(&self) -> bool {
        self.modal.is_some()
    }

    pub(super) fn pending(&self) -> bool {
        self.listing.is_some()
            || self.threads.is_some()
            || self.modal.as_ref().is_some_and(|m| m.job.is_some())
    }

    fn load(&mut self, workspace: WorkspaceId) {
        if self.scope != Some(workspace) {
            *self = Self {
                scope: Some(workspace),
                ..Self::default()
            };
        }
        if self.listing.is_none() {
            self.error = None;
            self.listing = background(move |c| work::bots(c, workspace.as_uuid()));
        }
    }
}

impl MainView {
    pub(super) fn assignment_home(&self) -> Option<WorkspaceId> {
        self.tabs()
            .active_tab()
            .home_workspace()
            .or_else(|| self.current_workspace())
    }

    pub(super) fn begin_assignment(
        &mut self,
        document: DocumentId,
        node: NodeId,
        mut excerpt: String,
        bot: Option<String>,
        task: bool,
    ) -> bool {
        // A pinned editor may belong to another workspace. A projected task
        // carries its own home, which takes precedence even over the tab's.
        let Some(workspace) = task
            .then(|| self.task_row(document, node))
            .flatten()
            .map(|row| row.workspace)
            .or_else(|| self.assignment_home())
        else {
            return false;
        };
        if self.assignments.open() {
            return false;
        }
        self.assignments.load(workspace);
        let anchor = bot
            .as_ref()
            .and_then(|_| {
                let caret = self.active_editing_leaf_ref()?.native_ime_rect()?;
                let pane = self.focused_view_rect();
                Some((pane.x + caret.x, pane.y + caret.y + caret.h))
            })
            .unwrap_or(self.pointer);
        let bot = bot.and_then(|id| {
            self.assignments
                .bots
                .iter()
                .find(|b| b.id.as_uuid().to_string() == id)
                .cloned()
        });
        let pages: Vec<_> = self
            .entries
            .iter()
            .filter(|_| self.current_workspace() == Some(workspace))
            .flatten()
            .filter(|e| e.trashed_at.is_none() && e.mime.is_none())
            .map(|e| SuppliedContextRef {
                workspace_id: workspace.as_uuid(),
                document_id: e.id.as_uuid(),
                title: e.title.clone(),
            })
            .collect();
        let parent = pages
            .iter()
            .find(|p| p.document_id == document.as_uuid())
            .cloned()
            .unwrap_or_else(|| SuppliedContextRef {
                workspace_id: workspace.as_uuid(),
                document_id: document.as_uuid(),
                title: if self.tabs().active_tab().edits() == Some(document) {
                    self.tabs().active_tab().label.clone()
                } else {
                    String::new()
                },
            });
        excerpt.truncate(excerpt.floor_char_boundary(4096));
        let page = if bot.is_some() {
            Page::Compose
        } else {
            Page::Bots
        };
        self.assignments.modal = Some(Composer {
            workspace,
            document,
            node,
            anchor,
            parent_menu: None,
            pages,
            draft: Draft {
                id: Uuid::new_v4(),
                preparation: Uuid::new_v4(),
                bots: bot.into_iter().collect(),
                mentions: Vec::new(),
                thread: None,
                files: Vec::new(),
                entity: EntityOrigin {
                    entity_kind: if task { "task" } else { "paragraph" }.into(),
                    workspace_id: workspace.as_uuid(),
                    document_id: document.as_uuid(),
                    node_id: Some(node.as_uuid()),
                    title_snapshot: parent.title.clone(),
                    excerpt_snapshot: excerpt,
                },
                context: vec![parent],
            },
            input: TextArea::new(&mut self.engine, theme::role::row()),
            job: None,
            submitting: false,
            error: None,
            page,
            focus: if page == Page::Compose {
                Action::Input
            } else {
                Action::Choose(0)
            },
            offset: 0,
            thumb: None,
            bounds: None,
            hits: Vec::new(),
        });
        true
    }

    /// **Feed the `@` picker everything the window can link to**: the *New
    /// chat* row, this workspace's Bots, the window's chats, its projects and
    /// terminals (ADR-000-objectlinks), and the folders kept on disk, in that
    /// order. Each section is fed only while its product is on, so a picker
    /// with Bots off and Koru AI on still offers chats, and the other way
    /// round; a folder on disk is offered wherever one is attached.
    pub(super) fn sync_assignment_picker(&mut self) -> bool {
        // First, so a mention made on the keystroke that closed the picker
        // is kept whatever follows.
        let kept = self.keep_folder_mentions();
        if !self.object_picker_open() {
            self.assignments.picker_open = false;
            self.assignments.threads = None;
            return kept;
        }
        let (new_chat, chats) = self.chat_picker_sections();
        let bots = self.assignment_picker_section();
        let (projects, terminals) = self.place_picker_sections();
        let folders = self.folder_picker_section();
        let sections: Vec<ExtraSection> = new_chat
            .into_iter()
            .chain(bots)
            .chain(chats)
            .chain(projects)
            .chain(terminals)
            .chain(folders)
            .collect();
        let Some(leaf) = self.active_editing_leaf() else {
            return kept;
        };
        let changed = leaf.set_entity_extras(sections) | kept;
        if !koru_features::bots() {
            return changed;
        }
        if let Overlay::Entity(picker) = &mut leaf.view_mut().overlay
            && let Some(id) = picker.take_bot_thread_request()
        {
            let bot = self
                .assignments
                .bots
                .iter()
                .find(|b| b.id.as_uuid().to_string() == id)
                .map(|b| b.id);
            self.assignments.requested_bot = id;
            self.assignments.threads =
                background(move |c| work::threads(c, bot.ok_or(Key::AssignUnavailable)?));
            return true;
        }
        changed
    }

    /// This workspace's Bots as a picker section, loading the roster once
    /// per opening. `None` with Bots off, or before the window knows which
    /// workspace the page belongs to.
    fn assignment_picker_section(&mut self) -> Option<ExtraSection> {
        if !koru_features::bots() {
            return None;
        }
        let workspace = self.assignment_home()?;
        if !self.assignments.picker_open || self.assignments.scope != Some(workspace) {
            self.assignments.load(workspace);
            // A roster already on screen is usable immediately, including
            // when the next keystroke is '#'. Refresh it once per opening.
            if self.assignments.bots.is_empty() {
                self.assignments.bots = self
                    .explore
                    .bots()
                    .bots()
                    .iter()
                    .filter(|bot| {
                        bot.home.as_uuid() == workspace.as_uuid() && !bot.archived && !bot.paused
                    })
                    .map(|bot| Bot {
                        id: bot.id,
                        name: bot.name.clone(),
                        avatar: bot.avatar,
                    })
                    .collect();
            }
            self.assignments.picker_open = true;
        }
        Some(ExtraSection {
            role: ASSIGN_BOT.into(),
            label: t(crate::format::lang(), Key::BotsMentionKind).into(),
            icon: Some(koru_draw::icons::ROBOT),
            choices: self
                .assignments
                .bots
                .iter()
                .map(|bot| ExtraChoice {
                    id: bot.id.as_uuid().to_string(),
                    face: Some(bot.avatar),
                    title: bot.name.clone(),
                    note: None,
                    folder: None,
                })
                .collect(),
            ..Default::default()
        })
    }

    pub(super) fn open_assignment_here(&mut self, ws: &koru_core::schema::WorkspaceDoc) -> bool {
        if !koru_features::bots()
            || self.profile_wait_visible()
            || self.bots_empty_visible()
            || self.page_has_focus()
            || (self.ai_visible() && self.ai_focused)
            || ((self.sidebar.is_open() || self.explore_preview) && self.explore.has_focus())
            || self.assignments.open()
        {
            return false;
        }
        let pane = self.focused_view_rect();
        enum Target {
            Document {
                document: DocumentId,
                title: String,
                anchor: Option<(f32, f32)>,
            },
            Node {
                document: DocumentId,
                node: NodeId,
                excerpt: String,
                task: bool,
                anchor: Option<(f32, f32)>,
            },
        }
        let tab_label = self.tabs().active_tab().label.clone();
        let tab_document = self.tabs().active_tab().edits();
        let target = match self.active_view() {
            super::TabView::Leaf(leaf) => {
                let Some(document) = tab_document else {
                    return false;
                };
                let Some((node, excerpt, is_title, caret)) =
                    leaf.request_keyboard_bot_assignment(ws)
                else {
                    return false;
                };
                let anchor = caret.map(|c| (pane.x + c.x, pane.y + c.y + c.h));
                if is_title {
                    let title = if excerpt.is_empty() {
                        tab_label
                    } else {
                        excerpt
                    };
                    Target::Document {
                        document,
                        title,
                        anchor,
                    }
                } else {
                    Target::Node {
                        document,
                        node,
                        excerpt,
                        task: false,
                        anchor,
                    }
                }
            }
            super::TabView::MiniApp(app) => {
                let Some(document) = tab_document else {
                    return false;
                };
                if !app.owns(ws) {
                    return false;
                }
                let Some(leaf) = app.focused_leaf() else {
                    return false;
                };
                let Some((node, excerpt, _, caret)) = leaf.request_keyboard_bot_assignment(ws)
                else {
                    return false;
                };
                let anchor = caret.map(|c| (pane.x + c.x, pane.y + c.y + c.h));
                Target::Node {
                    document,
                    node,
                    excerpt,
                    task: false,
                    anchor,
                }
            }
            super::TabView::Tasks(tasks) => {
                if let Some((_, _, offset, true)) = tasks.assignment_note() {
                    let Some(document) = tab_document else {
                        return false;
                    };
                    let Some(leaf) = tasks.body_leaf_in(ws) else {
                        return false;
                    };
                    let Some((node, excerpt, _, caret)) = leaf.request_keyboard_bot_assignment(ws)
                    else {
                        return false;
                    };
                    let anchor =
                        caret.map(|c| (pane.x + offset.0 + c.x, pane.y + offset.1 + c.y + c.h));
                    Target::Node {
                        document,
                        node,
                        excerpt,
                        task: false,
                        anchor,
                    }
                } else if let Some((row, at)) = tasks.assignment_target() {
                    Target::Node {
                        document: row.document,
                        node: row.node,
                        excerpt: row.title.clone(),
                        task: true,
                        anchor: Some((pane.x + at.0, pane.y + at.1)),
                    }
                } else {
                    return false;
                }
            }
            _ => return false,
        };
        let (opened, anchor) = match target {
            Target::Document {
                document,
                title,
                anchor,
            } => (self.begin_document_assignment(document, title), anchor),
            Target::Node {
                document,
                node,
                excerpt,
                task,
                anchor,
            } => (
                self.begin_assignment(document, node, excerpt, None, task),
                anchor,
            ),
        };
        if opened
            && let Some(anchor) = anchor
            && let Some(m) = self.assignments.modal.as_mut()
        {
            m.anchor = anchor;
        }
        opened
    }

    pub(super) fn assignment_flyout(&mut self, ws: &koru_core::schema::WorkspaceDoc) -> bool {
        if !koru_features::bots() || self.assignments.open() {
            return false;
        }
        let Some(document) = self.tabs().active_tab().edits() else {
            return false;
        };
        let Some(leaf) = self.active_editing_leaf() else {
            return false;
        };
        let Some((mut parent, mut row)) = leaf.assignment_flyout(ws) else {
            return false;
        };
        let Some((node, excerpt, bot)) = leaf.view_mut().wants_assignment.take() else {
            return false;
        };
        let pane = self.focused_view_rect();
        for r in [&mut row, &mut parent] {
            r.x += pane.x;
            r.y += pane.y;
        }
        if self.begin_assignment(document, node, excerpt, bot, false)
            && let Some(m) = self.assignments.modal.as_mut()
        {
            m.parent_menu = Some((parent, row));
            m.anchor = (parent.x, row.y + row.h);
            return true;
        }
        false
    }

    pub(super) fn maintain_assignments(&mut self) -> bool {
        if !koru_features::bots() {
            return false;
        }
        let mut changed = false;
        if let Some(result) = poll(&mut self.assignments.listing) {
            match result {
                Ok(bots) => self.assignments.bots = bots,
                Err(error) => self.assignments.error = Some(error),
            }
            if let Some(m) = &mut self.assignments.modal
                && m.page == Page::Bots
            {
                m.show_bots(&self.assignments.bots);
            }
            changed = true;
            if self.assignments.picker_open {
                self.sync_assignment_picker();
            }
        }
        if let Some(result) = poll(&mut self.assignments.threads) {
            let bot = self.assignments.requested_bot.clone();
            if let Some(leaf) = self.active_editing_leaf()
                && let Overlay::Entity(picker) = &mut leaf.view_mut().overlay
            {
                changed |= picker
                    .set_bot_threads(&bot, result.map_err(|k| t(crate::format::lang(), k).into()));
            }
        }
        if let Some(modal) = self.assignments.modal.as_mut() {
            if let Some(result) = poll(&mut modal.job) {
                modal.hits.clear();
                modal.submitting = false;
                let result = result.and_then(|(draft, result)| {
                    modal.draft = draft;
                    result
                });
                if let Ok(Some(thread)) = result {
                    // Remember zero even if the first reply lands after shutdown.
                    // Replaying an assignment never lowers an existing mark.
                    super::chat_status::reply_unread(
                        koru_ai_core::ChatId::from_uuid(thread),
                        0,
                        true,
                    );
                    let open_room = modal.draft.bots.len() > 1;
                    self.pending_assignment_pills.push(AssignmentPill {
                        remove: None,
                        workspace: modal.workspace,
                        document: modal.document,
                        node: modal.node,
                        thread,
                        label: match modal.draft.bots.as_slice() {
                            [] => String::new(),
                            [bot] => format!("@{}", bot.name),
                            members => room_bot_count(members.len(), crate::format::lang()),
                        },
                    });
                    self.assignments.modal = None;
                    if open_room {
                        self.open_assignment_chat(koru_ai_core::ChatId::from_uuid(thread));
                    }
                } else {
                    modal.error = result.err();
                    if modal.draft.bots.is_empty() {
                        modal.show_bots(&self.assignments.bots);
                    }
                }
                changed = true;
            }
        } else if let Some(document) = self.tabs().active_tab().edits()
            && let Some((node, excerpt, bot)) = self
                .active_editing_leaf()
                .and_then(|leaf| leaf.view_mut().wants_assignment.take())
        {
            changed |= self.begin_assignment(document, node, excerpt, bot, false);
        }
        changed
    }

    fn assignment_action(&mut self, action: Action) {
        if matches!(action, Action::Cancel | Action::Choose(_) | Action::New)
            && self
                .assignments
                .modal
                .as_mut()
                .and_then(|m| m.parent_menu.take())
                .is_some()
            && let Some(leaf) = self.active_editing_leaf()
        {
            leaf.finish_assignment_flyout();
        }
        let Some(modal) = self.assignments.modal.as_mut() else {
            return;
        };
        if modal.job.is_some()
            && (modal.submitting || !matches!(action, Action::Cancel | Action::Close))
        {
            return;
        }
        let job = match action {
            Action::Cancel | Action::Close | Action::New => {
                let workspace =
                    koru_store_core::ids::WorkspaceId::from_uuid(modal.workspace.as_uuid());
                let waiting = modal.job.take();
                let cancel = modal.draft.cancel();
                if waiting.is_some() || cancel.is_some() {
                    // A file picker or upload can finish after dismissal. Its
                    // result may be the first time we know the draft id.
                    let _ = background(move |c| {
                        let prepared = waiting
                            .and_then(|rx| rx.recv().ok()?.ok()?.0.cancel())
                            .or(cancel);
                        if let Some(command) = prepared {
                            let _ = c.ai().bot_thread(&command);
                        }
                        Ok(())
                    });
                }
                self.assignments.modal = None;
                if action == Action::New {
                    self.open_new_bot_dialog_in(workspace);
                }
                return;
            }
            Action::Retry => {
                let workspace = modal.workspace;
                self.assignments.load(workspace);
                return;
            }
            Action::Address(index) => {
                modal.draft.address(index);
                modal.focus = action;
                return;
            }
            Action::Choose(index) | Action::RemoveBot(index) => {
                let mut members = modal.draft.bots.clone();
                if matches!(action, Action::Choose(_)) {
                    let Some(bot) = self.assignments.bots.get(index) else {
                        return;
                    };
                    if members.len() >= work::MAX_BOTS || modal.draft.includes(bot.id) {
                        return;
                    }
                    members.push(bot.clone());
                } else if index < members.len() {
                    members.remove(index);
                } else {
                    return;
                }
                modal.page(Page::Compose);
                if modal.draft.thread.is_some() && modal.draft.files.is_empty() {
                    Job::Switch(members)
                } else {
                    modal.error = modal
                        .draft
                        .switch_with(members, |_| Err(Key::AssignUnavailable))
                        .err();
                    if modal.draft.bots.is_empty() {
                        modal.show_bots(&self.assignments.bots);
                    }
                    return;
                }
            }
            Action::Context(index) => {
                if let Some(page) = modal.pages.get(index) {
                    modal.draft.toggle(page.clone());
                }
                modal.page(Page::Compose);
                return;
            }
            Action::Remove(index) => {
                modal.hits.clear();
                if index < modal.draft.context.len() {
                    modal.draft.context.remove(index);
                }
                modal.focus = Action::Input;
                return;
            }
            Action::Go(Page::Bots) => {
                modal.show_bots(&self.assignments.bots);
                return;
            }
            Action::Go(page) => {
                modal.page(page);
                return;
            }
            Action::Input => {
                modal.focus = action;
                return;
            }
            Action::RemoveFile(index) => Job::Remove(index),
            Action::Files => {
                modal.page(Page::Compose);
                Job::Attach(t(crate::format::lang(), Key::AssignAddFiles).into())
            }
            Action::Submit => Job::Submit(modal.input.value()),
        };
        let mut draft = modal.draft.clone();
        modal.error = None;
        modal.submitting = matches!(job, Job::Submit(_));
        modal.job = background(move |client| {
            let answer = draft.run(&client, job);
            Ok((draft, answer))
        });
    }
}

#[cfg(test)]
mod tests;
