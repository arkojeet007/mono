// SPDX-License-Identifier: MPL-2.0

//! **Inline objects, the window's half** (ADR-000-objectlinks).
//!
//! A paragraph can carry a link to a chat, a Bot, a project or a terminal
//! session. The editor draws one and says when it was pressed; everything
//! that needs to know what a chat *is* lives here, because the window is the
//! only place that holds the chat tabs and the lists the names come from.
//!
//! **A chat from a paragraph** (`/chat`, or the `@` picker's *New chat*).
//! The editor hands over the paragraph and its words and writes nothing. The
//! window opens a new chat tab in front with the page and the passage in its
//! composer, and the tab remembers where it came from. When the service
//! accepts that chat's first message, the paragraph is owed one link, which
//! the shell writes wherever the page is by then
//! (`koru_workspace_host::runpill::ChatOriginPill`). A chat nobody sent
//! anything to leaves the page as it was.
//!
//! **What a link says** (`push_object_pills`). The pages on screen say which
//! chats they link to; the window answers each from the list it already
//! holds — its current title, or that this device does not have it — and
//! says nothing about one it has not heard about, which the editor draws
//! from the label stored in the page. Absence from the list is not an
//! answer, because the list is this profile's and the chat may be another
//! profile's: the window asks once through the label read the Bot doors use
//! (`ChatLabels`), and only *not found* dims a link.
//!
//! **Opening one** (`open_chat_object`). A chat object is not a chat link:
//! it always names an ordinary Koru AI chat, and it says why when it cannot
//! open, where a link is dropped quietly.
//!
//! **A Bot, a project and a terminal** are linked from the same picker and
//! answered from the lists the window already holds: the Bots roster, and
//! the session host's projects and sessions. Each is dimmed only on a
//! definite answer — a roster that has loaded for the page's own workspace,
//! a catalog the session host has actually sent — and each opener says in
//! one line why it could not open. A project link shows the project and
//! never starts an agent on it.

use std::collections::{HashMap, HashSet};

use koru_ai_core::bots::BotId;
use koru_ai_ui::ChatId;
use koru_core::attributes::ObjectKind;
use koru_core::{DocumentId, NodeId};
use koru_editor::components::Overlay;
use koru_editor::components::entity_picker::{ExtraChoice, ExtraSection, NEW_CHAT};
use koru_editor::pillinfo::{ObjectPresentation, object_id_in_key};
use koru_editor::view_state::ObjectRef;
use koru_editor::{ChatTarget, Editing, OpenWhere};
use koru_i18n::{Key, t};
use koru_session_protocol::{ProfileKind, ProjectId, SessionId};
use koru_workspace_host::runpill::ChatOriginPill;

use super::{MainView, Tab, TabView, ToastPayload};
use crate::ai_chat_view::PassageOrigin;
use crate::bots::labels::Resolved;
use crate::bots::roster::Load as RosterLoad;

/// How long a click on a Bot waits for the roster before the window says
/// the Bots list is not answering.
const HELD_BOT_PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// What the window keeps about inline objects between passes.
#[derive(Default)]
pub(super) struct ObjectLinks {
    /// The chats the pages on screen link to, as of this pass, each with
    /// the key its page draws it under.
    chats: Vec<(ChatId, String)>,
    /// The Bots they link to, each with its key and the workspace the page
    /// that links it belongs to: the roster lists one workspace's Bots, and
    /// its silence about a Bot is an answer only for a page of that one.
    bots: Vec<(BotId, String, Option<uuid::Uuid>)>,
    /// The projects and the terminal sessions they link to.
    projects: Vec<(ProjectId, String)>,
    sessions: Vec<(SessionId, String)>,
    /// Chats whose whereabouts were asked about for a link's sake: once
    /// each for the life of the window. A click asks afresh.
    asked: HashSet<ChatId>,
    /// Clicks on a chat object the window could not place, held until the
    /// label read answers.
    held: Vec<HeldChatObject>,
    /// Clicks on a Bot made before the roster had loaded, held until it
    /// answers, each with when it was made.
    held_bots: Vec<(BotId, std::time::Instant)>,
}

/// A click on a chat object, held: the chat, and the door it was asked by.
struct HeldChatObject {
    chat: ChatId,
    where_: OpenWhere,
}

impl MainView {
    /// The window's first pass over inline objects, before the lists are
    /// read: a chat asked for from a paragraph, the links chats owe the
    /// paragraphs they came from, and which chats the pages on screen link
    /// to — which is what decides whether the chats list is worth starting.
    pub(super) fn maintain_object_links(&mut self) -> bool {
        let asked = self
            .active_editing_leaf()
            .and_then(|leaf| leaf.view_mut().wants_chat.take());
        let started = match asked {
            Some((node, passage)) => self.start_chat_about(node, &passage),
            None => false,
        };
        self.note_linked_objects();
        started | self.collect_chat_origin_links()
    }

    /// **Whether a chat can be started from the page in front**: Koru AI is
    /// on, and the window knows which document and workspace the paragraph
    /// belongs to. What [`start_chat_about`](Self::start_chat_about) needs,
    /// asked first by the picker so it never offers a row that does nothing.
    fn can_start_chat_here(&self) -> bool {
        koru_features::ai()
            && self.tabs().active_tab().edits().is_some()
            && self.assignment_home().is_some()
    }

    /// **Start a chat about one paragraph of the page in front**: a new chat
    /// tab, in front, with the page as a chip in its composer and the
    /// paragraph quoted under it — the tab *Open in chat* makes, opened as a
    /// tab rather than a split. Where the person was is where Back returns.
    /// Nothing is written to the page here.
    pub(super) fn start_chat_about(&mut self, node: NodeId, passage: &str) -> bool {
        if !koru_features::ai() {
            return false;
        }
        let (Some(document), Some(workspace)) =
            (self.tabs().active_tab().edits(), self.assignment_home())
        else {
            return false;
        };
        let title = self.object_origin_title(document);
        let tab = Tab::ai_chat_about_passage(
            koru_store_core::DocumentId::from_uuid(document.as_uuid()),
            title,
            passage,
            PassageOrigin {
                workspace,
                document,
                node,
            },
        );
        self.record_jump();
        self.tabs_mut().push(tab);
        true
    }

    /// What the page a chat is started from is called: the tab's own label
    /// when the tab *is* that page, the catalog's title when the page is
    /// edited inside something else (a task's note, a mini-app).
    fn object_origin_title(&self, document: DocumentId) -> String {
        let tab = self.tabs().active_tab();
        if tab.document == Some(document) {
            return tab.label.clone();
        }
        self.entries
            .iter()
            .flatten()
            .find(|entry| entry.id == document)
            .map(|entry| entry.title.clone())
            .unwrap_or_default()
    }

    /// Ask every chat tab whether the first message of a chat started from a
    /// paragraph was just accepted, and queue that paragraph's link. A flag
    /// per tab, and only a tab opened by `/chat` has anything to say.
    fn collect_chat_origin_links(&mut self) -> bool {
        let mut links = Vec::new();
        for (_, group) in self.panes.iter_groups_mut() {
            for tab in group.tabs_mut().iter_mut() {
                if let TabView::AiChat(view) = &mut tab.view
                    && let Some(link) = view.take_origin_link()
                {
                    links.push(link);
                }
            }
        }
        let queued = !links.is_empty();
        for (origin, first) in links {
            // The start of what the person sent; the word for a chat when
            // they sent the page and the passage and nothing of their own.
            // Cut to a label's length where it is stored.
            let label = match first.opening.trim() {
                "" => koru_editor::pillinfo::object_kind_word(ObjectKind::Chat).to_owned(),
                opening => opening.to_owned(),
            };
            self.pending_chat_origin_pills.push(ChatOriginPill {
                workspace: origin.workspace,
                document: origin.document,
                node: origin.node,
                chat: first.chat.as_uuid(),
                label,
            });
        }
        queued
    }
}

// ------------------------------------------------------- what a link says

impl MainView {
    /// **What the pages on screen link to.** Read from the page in front of
    /// each column — a page nobody can see is asked about when it is shown —
    /// out of the pills its rows already hold, so this is a walk over
    /// retained layout and never a read of a document.
    fn note_linked_objects(&mut self) {
        let mut chats: Vec<(ChatId, String)> = Vec::new();
        let mut bots: Vec<(BotId, String, Option<uuid::Uuid>)> = Vec::new();
        let mut projects: Vec<(ProjectId, String)> = Vec::new();
        let mut sessions: Vec<(SessionId, String)> = Vec::new();
        let current = self.current_workspace();
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.active();
            let Some(tab) = group.tabs_mut().get_mut(active) else {
                continue;
            };
            let home = tab
                .home_workspace()
                .or(current)
                .map(|workspace| workspace.as_uuid());
            let Some(leaf) = tab.view.retained_leaf_mut() else {
                continue;
            };
            for (kind, key) in leaf.object_pill_keys() {
                let Some(id) = object_id_in_key(kind, &key) else {
                    continue;
                };
                match kind {
                    ObjectKind::Chat => {
                        if let Ok(id) = uuid::Uuid::parse_str(id)
                            && !chats.iter().any(|(_, seen)| *seen == key)
                        {
                            chats.push((ChatId::from_uuid(id), key));
                        }
                    }
                    ObjectKind::Bot => {
                        if let Ok(id) = uuid::Uuid::parse_str(id)
                            && !bots.iter().any(|(_, seen, _)| *seen == key)
                        {
                            bots.push((BotId::from_uuid(id), key, home));
                        }
                    }
                    ObjectKind::Project => {
                        if let Ok(id) = id.parse::<ProjectId>()
                            && !projects.iter().any(|(_, seen)| *seen == key)
                        {
                            projects.push((id, key));
                        }
                    }
                    ObjectKind::Session => {
                        if let Ok(id) = id.parse::<SessionId>()
                            && !sessions.iter().any(|(_, seen)| *seen == key)
                        {
                            sessions.push((id, key));
                        }
                    }
                }
            }
        }
        self.object_links.chats = chats;
        self.object_links.bots = bots;
        self.object_links.projects = projects;
        self.object_links.sessions = sessions;
    }

    /// Whether the `@` picker that can link to an object is open on the page
    /// in front: not the move picker, not the link picker, and not on a page
    /// that cannot be written.
    pub(super) fn object_picker_open(&self) -> bool {
        self.active_editing_leaf_ref().is_some_and(|leaf| {
            !leaf.view().read_only
                && matches!(
                    &leaf.view().overlay,
                    Overlay::Entity(picker) if !picker.move_mode && !picker.link_mode
                )
        })
    }

    /// **Whether something other than the sidebar needs the chats list**: a
    /// page on screen links to a chat, or the `@` picker that offers chats
    /// is open. Never with Koru AI off: nothing then names a chat.
    pub(super) fn object_links_want_chats(&self) -> bool {
        koru_features::ai() && (!self.object_links.chats.is_empty() || self.object_picker_open())
    }

    /// **Whether something other than the sidebar needs the Bots roster**:
    /// a page on screen links to a Bot, or a click on one is waiting for
    /// the roster to say who it is. Never with Agents off: nothing then
    /// opens a Bot. The `@` picker has its own listing and does not ask.
    pub(super) fn object_links_want_bots(&self) -> bool {
        crate::bots::shown()
            && (!self.object_links.bots.is_empty() || !self.object_links.held_bots.is_empty())
    }

    /// **Tell every page on screen what its links are called now**, after
    /// the lists were read on this pass. A comparison per link when nothing
    /// moved; `true` when a page owes a repaint.
    pub(super) fn push_object_pills(&mut self) -> bool {
        let links = &self.object_links;
        if links.chats.is_empty()
            && links.bots.is_empty()
            && links.projects.is_empty()
            && links.sessions.is_empty()
        {
            return false;
        }
        let objects = self.object_presentations();
        if objects.is_empty() {
            return false;
        }
        let mut changed = false;
        for (_, group) in self.panes.iter_groups_mut() {
            let active = group.active();
            if let Some(leaf) = group
                .tabs_mut()
                .get_mut(active)
                .and_then(|tab| tab.view.retained_leaf_mut())
            {
                changed |= leaf.set_object_pills(&objects);
            }
        }
        changed
    }

    /// **What the window can say for certain about each linked object.**
    /// Everything it cannot is left out, and a link left out keeps drawing
    /// the label stored in the page — the window not having heard is not a
    /// state of the thing.
    fn object_presentations(&mut self) -> HashMap<String, ObjectPresentation> {
        let mut objects = HashMap::new();
        self.present_bots(&mut objects);
        self.present_projects(&mut objects);
        self.present_sessions(&mut objects);
        self.present_chats(&mut objects);
        objects
    }

    /// **Bots.** In the roster: its name and the face it wears now. Not in a
    /// roster that has loaded for the workspace the page belongs to: this
    /// device does not have it (archived, deleted, or never here), and it
    /// keeps the name it was linked under. A roster about another workspace
    /// says nothing about a Bot it does not list.
    fn present_bots(&self, objects: &mut HashMap<String, ObjectPresentation>) {
        if !crate::bots::shown() || self.object_links.bots.is_empty() {
            return;
        }
        let roster = self.explore.bots();
        let loaded = roster.load() == RosterLoad::Ready;
        let about = roster.workspace().map(|workspace| workspace.as_uuid());
        let lang = crate::format::lang();
        for (bot, key, home) in &self.object_links.bots {
            let now = match roster.row(*bot) {
                Some(row) => ObjectPresentation {
                    name: Some(row.display_name(lang)),
                    unavailable: false,
                    face: Some(row.avatar),
                },
                None if loaded && about.is_some() && *home == about => ObjectPresentation {
                    name: None,
                    unavailable: true,
                    face: None,
                },
                None => continue,
            };
            objects.insert(key.clone(), now);
        }
    }

    /// **Projects.** In the session host's catalog: its name. Not in a
    /// catalog the host has sent: this device does not have it. Before the
    /// host has said anything, and with Koru Projects off, nothing.
    fn present_projects(&self, objects: &mut HashMap<String, ObjectPresentation>) {
        if !koru_features::code() || !self.explore.agent_projects_heard() {
            return;
        }
        for (project, key) in &self.object_links.projects {
            let name = self.explore.agent_project_name(*project).map(str::trim);
            objects.insert(
                key.clone(),
                ObjectPresentation {
                    name: name.filter(|name| !name.is_empty()).map(str::to_owned),
                    unavailable: name.is_none(),
                    face: None,
                },
            );
        }
    }

    /// **Terminal sessions.** Alive: its name. Ended, or not in a catalog
    /// the host has sent — which is every session after Koru restarts —
    /// *Session ended*. An agent's session with Agents off is not spoken
    /// for: it draws the label it was linked under.
    fn present_sessions(&self, objects: &mut HashMap<String, ObjectPresentation>) {
        if !self.explore.agent_sessions_heard() {
            return;
        }
        let lang = crate::format::lang();
        for (session, key) in &self.object_links.sessions {
            let now = match self.explore.agent_session(*session) {
                Some(live) if crate::code::projection::terminal_to_go_to(live, None) => {
                    if super::launcher::session_kind(live) == ProfileKind::Agent
                        && !koru_features::agents()
                    {
                        continue;
                    }
                    let name = live.display_name.trim();
                    ObjectPresentation {
                        name: (!name.is_empty()).then(|| name.to_owned()),
                        unavailable: false,
                        face: None,
                    }
                }
                _ => ObjectPresentation {
                    name: Some(t(lang, Key::ObjectSessionEnded).to_owned()),
                    unavailable: true,
                    face: None,
                },
            };
            objects.insert(key.clone(), now);
        }
    }

    /// **Chats.** In this window's list: its title. Not in a list that has
    /// loaded, and the label read said *not found*: this device does not
    /// have it. Not in the list and never asked about: asked now, once.
    fn present_chats(&mut self, objects: &mut HashMap<String, ObjectPresentation>) {
        if !koru_features::ai() || self.object_links.chats.is_empty() {
            return;
        }
        let surface = self.explore.chats();
        let loaded = surface.load() == koru_chats_ui::Load::Ready;
        let mut ask = Vec::new();
        for (chat, key) in &self.object_links.chats {
            if let Some(listed) = surface.chats().iter().find(|listed| listed.id == *chat) {
                let title = listed.title.trim();
                objects.insert(
                    key.clone(),
                    ObjectPresentation {
                        name: (!title.is_empty()).then(|| title.to_owned()),
                        unavailable: false,
                        face: None,
                    },
                );
            } else if !loaded {
                continue;
            } else if self.bot_labels.missing(*chat) {
                objects.insert(
                    key.clone(),
                    ObjectPresentation {
                        name: None,
                        unavailable: true,
                        face: None,
                    },
                );
            } else if !self.object_links.asked.contains(chat) {
                ask.push(*chat);
            }
        }
        for chat in ask {
            // A full queue is asked again on a later pass.
            if self.bot_labels.ask(chat, crate::search::gateway_root()) {
                self.object_links.asked.insert(chat);
            }
        }
    }

    /// **The picker's two chat sections**: the *New chat* row, offered where
    /// a chat can be started from this page, and this window's chats, which
    /// stay out until what is typed asks for one. A private chat is not
    /// offered — its name would be written into a page other people read —
    /// and neither is a Bot's conversation, which is linked from its Bot.
    pub(super) fn chat_picker_sections(&self) -> (Option<ExtraSection>, Option<ExtraSection>) {
        if !koru_features::ai() {
            return (None, None);
        }
        let lang = crate::format::lang();
        let icon = Some(koru_draw::pill::ObjectGlyph::Chat.glyph());
        let new_chat = self.can_start_chat_here().then(|| ExtraSection {
            label: t(lang, Key::AiKoruProvider).into(),
            role: NEW_CHAT.into(),
            icon,
            choices: vec![ExtraChoice {
                id: NEW_CHAT.into(),
                face: None,
                title: t(lang, Key::ChatsNew).into(),
                note: None,
                folder: None,
            }],
            ..Default::default()
        });
        let chats = ExtraSection {
            label: t(lang, Key::ObjectKindChat).into(),
            role: koru_core::attributes::ROLE_CHAT.into(),
            icon,
            choices: self
                .explore
                .chats()
                .chats()
                .iter()
                .filter(|chat| !chat.private && chat.bot.is_none() && !chat.title.trim().is_empty())
                .map(|chat| ExtraChoice {
                    id: chat.id.as_uuid().to_string(),
                    face: None,
                    title: chat.title.trim().to_owned(),
                    note: None,
                    folder: None,
                })
                .collect(),
            show_when_empty: false,
        };
        (new_chat, Some(chats))
    }

    /// **The picker's projects and terminals**, both out of sight until
    /// what is typed asks for one. Projects with Koru Projects on. A
    /// terminal is offered when it is one the person could go to: alive, not
    /// a chat's own process, not a Run's, and an agent's only with Agents on
    /// — the launcher's rule and the Projects sidebar's, from the one
    /// function they share.
    pub(super) fn place_picker_sections(&self) -> (Option<ExtraSection>, Option<ExtraSection>) {
        let lang = crate::format::lang();
        let projects = koru_features::code().then(|| ExtraSection {
            label: t(lang, Key::ObjectKindProject).into(),
            role: koru_core::attributes::ROLE_PROJECT.into(),
            icon: Some(koru_draw::pill::ObjectGlyph::Project.glyph()),
            choices: self
                .explore
                .agent_projects()
                .iter()
                .filter(|project| !project.name.trim().is_empty())
                .map(|project| ExtraChoice {
                    id: project.id.to_string(),
                    face: None,
                    title: project.name.trim().to_owned(),
                    note: None,
                    folder: None,
                })
                .collect(),
            show_when_empty: false,
        });
        let claimed = self.explore.run_claimed_sessions();
        let terminals = ExtraSection {
            label: t(lang, Key::ObjectKindTerminal).into(),
            role: koru_core::attributes::ROLE_SESSION.into(),
            icon: Some(koru_draw::pill::ObjectGlyph::Terminal.glyph()),
            choices: self
                .running_sessions(Some(&claimed))
                .map(|session| ExtraChoice {
                    id: session.id.to_string(),
                    face: None,
                    title: match session.display_name.trim() {
                        "" => t(lang, Key::ObjectKindTerminal).to_owned(),
                        name => name.to_owned(),
                    },
                    // Which project it runs in, where two are called the same.
                    note: session
                        .project_id
                        .and_then(|project| self.explore.agent_project_name(project))
                        .map(str::to_owned),
                    folder: None,
                })
                .collect(),
            show_when_empty: false,
        };
        (projects, Some(terminals))
    }
}

// ------------------------------------------------------------ opening one

impl MainView {
    /// Drain the inline object a click or an Enter in the page in front
    /// asked to open.
    pub(super) fn drain_wants_object_open(&mut self) -> bool {
        let asked = self
            .active_editing_leaf()
            .and_then(|leaf| leaf.take_wants_object_open());
        match asked {
            Some((object, where_)) => self.open_object(object, where_),
            None => false,
        }
    }

    /// Open what an inline object names, where the person asked.
    pub(super) fn open_object(&mut self, object: ObjectRef, where_: OpenWhere) -> bool {
        match object {
            ObjectRef::Chat(chat) => self.open_chat_object(chat, where_),
            // Each of these has one tab per window, focused or opened:
            // there is no second place to ask for.
            ObjectRef::Bot(bot) => self.open_bot_object(bot),
            ObjectRef::Project(project) => self.open_project_object(project),
            ObjectRef::Session(session) => self.open_session_object(session),
        }
    }

    /// **Open the Bot a Bot object or a `koru://bot/…` link names**: its
    /// tab, focused or opened, from the roster's row. In order:
    ///
    /// 1. Agents off: the reason, said.
    /// 2. A Bot the roster lists: opened.
    /// 3. A roster that has loaded and does not list it: *not available*.
    /// 4. A roster that could not load says what it says in its own column
    ///    — an outage and a refusal stay different messages.
    /// 5. A roster not read yet: the click is **held** and the roster
    ///    started ([`Self::open_held_bot_objects`]).
    pub(super) fn open_bot_object(&mut self, bot: uuid::Uuid) -> bool {
        if !crate::bots::shown() {
            tracing::info!(
                target: "koru::object_links",
                bot = %bot,
                "Bot object not opened: Agents is off"
            );
            return self.say_object_reason(Key::ObjectBotNeedsAgents);
        }
        let id = BotId::from_uuid(bot);
        let roster = self.explore.bots();
        if let Some(row) = roster.row(id).cloned() {
            return self.open_bot_tab(row);
        }
        match roster.load() {
            RosterLoad::Ready => {
                tracing::info!(
                    target: "koru::object_links",
                    bot = %bot,
                    "Bot object not opened: the roster does not list the Bot"
                );
                self.say_object_reason(Key::ObjectBotUnavailable)
            }
            RosterLoad::Unavailable | RosterLoad::Denied | RosterLoad::UpdateRequired => {
                let line = roster.notice().unwrap_or(Key::BotsUnavailable);
                self.say_object_reason(line)
            }
            RosterLoad::Cold | RosterLoad::Loading => {
                let now = std::time::Instant::now();
                match self
                    .object_links
                    .held_bots
                    .iter_mut()
                    .find(|(held, _)| *held == id)
                {
                    Some((_, since)) => *since = now,
                    None => self.object_links.held_bots.push((id, now)),
                }
                tracing::debug!(
                    target: "koru::object_links",
                    bot = %bot,
                    "Bot object held: the roster has not been read yet"
                );
                // The roster's pass sees the need and starts it: a pass is
                // owed even though nothing on screen moved.
                true
            }
        }
    }

    /// **Open the Bots that were clicked before the roster had loaded**,
    /// after the roster's pass. Listed: opened. A roster that loaded
    /// without it: *not available*. A roster that could not load, or one
    /// that has not answered in [`HELD_BOT_PATIENCE`]: what the Bots column
    /// says about itself. `true` when the window owes a repaint.
    pub(super) fn open_held_bot_objects(&mut self) -> bool {
        if self.object_links.held_bots.is_empty() {
            return false;
        }
        if !crate::bots::shown() {
            // Switched off while the answer was on its way.
            self.object_links.held_bots.clear();
            return self.say_object_reason(Key::ObjectBotNeedsAgents);
        }
        let load = self.explore.bots().load();
        let now = std::time::Instant::now();
        let held = std::mem::take(&mut self.object_links.held_bots);
        let mut changed = false;
        for (bot, since) in held {
            if let Some(row) = self.explore.bots().row(bot).cloned() {
                changed |= self.open_bot_tab(row);
                continue;
            }
            changed |= match load {
                RosterLoad::Ready => self.say_object_reason(Key::ObjectBotUnavailable),
                RosterLoad::Unavailable | RosterLoad::Denied | RosterLoad::UpdateRequired => {
                    let line = self.explore.bots().notice().unwrap_or(Key::BotsUnavailable);
                    self.say_object_reason(line)
                }
                RosterLoad::Cold | RosterLoad::Loading
                    if now.duration_since(since) >= HELD_BOT_PATIENCE =>
                {
                    self.say_object_reason(Key::BotsUnavailable)
                }
                RosterLoad::Cold | RosterLoad::Loading => {
                    self.object_links.held_bots.push((bot, since));
                    false
                }
            };
        }
        changed
    }

    /// **Open the project a project object names**: the navigator turns to
    /// Projects and the project's page is shown — its main worktree for a
    /// Git project, the *New session* view for a folder Git does not
    /// manage. **Never starts an agent.** With Koru Projects off, and for a
    /// project this device does not have, the reason, said.
    pub(super) fn open_project_object(&mut self, project: uuid::Uuid) -> bool {
        if !koru_features::code() {
            tracing::info!(
                target: "koru::object_links",
                project = %project,
                "project object not opened: Koru Projects is off"
            );
            return self.say_object_reason(Key::ObjectProjectNeedsProjects);
        }
        let known = project
            .to_string()
            .parse::<ProjectId>()
            .ok()
            .filter(|id| self.explore.agent_project_name(*id).is_some());
        match known {
            Some(id) => self.open_project_link(id),
            // The session host has not said what projects there are: that
            // is an outage, and it is said as one.
            None if !self.explore.agent_projects_heard() => self.say_sessions_unavailable(),
            None => {
                tracing::info!(
                    target: "koru::object_links",
                    project = %project,
                    "project object not opened: this device does not have the project"
                );
                self.say_object_reason(Key::ObjectProjectElsewhere)
            }
        }
    }

    /// **Open the terminal a terminal object names**: its tab, focused or
    /// opened. A session that ended, or one Koru no longer knows, says so;
    /// an agent's session with Agents off says that instead.
    pub(super) fn open_session_object(&mut self, session: uuid::Uuid) -> bool {
        let id = session.to_string().parse::<SessionId>().ok();
        let summary = id.and_then(|id| self.explore.agent_session(id));
        let live =
            summary.filter(|summary| crate::code::projection::terminal_to_go_to(summary, None));
        match (id, live) {
            (Some(id), Some(live)) => {
                if super::launcher::session_kind(live) == ProfileKind::Agent
                    && !koru_features::agents()
                {
                    tracing::info!(
                        target: "koru::object_links",
                        session = %session,
                        "terminal object not opened: Agents is off"
                    );
                    return self.say_object_reason(Key::ObjectSessionNeedsAgents);
                }
                // A session a Run drives is watched, never attached to:
                // the navigator's own rule for the same session.
                if self.explore.session_belongs_to_a_run(id) {
                    self.open_session_tab_watching(id)
                } else {
                    self.open_session_tab_for_existing(id)
                }
            }
            _ if !self.explore.agent_sessions_heard() => self.say_sessions_unavailable(),
            _ => {
                tracing::info!(
                    target: "koru::object_links",
                    session = %session,
                    "terminal object not opened: the session has ended"
                );
                self.say_object_reason(Key::ObjectSessionGone)
            }
        }
    }

    /// **Open the chat a chat object names** — the one opener a click, an
    /// Enter and the place chooser share. In order:
    ///
    /// 1. Koru AI off: the reason, said. The chat door is not tried, since
    ///    it drops an ordinary chat silently with Koru AI off.
    /// 2. A chat this window lists, or one a tab already shows: opened as a
    ///    `koru://chat/…` link is.
    /// 3. Anything else is **held** while the label read is asked whether
    ///    this device has it ([`Self::open_held_chat_objects`]). With no way
    ///    to ask it opens as a link does, and the chat tab says what it says
    ///    about a chat it cannot read.
    pub(super) fn open_chat_object(&mut self, chat: uuid::Uuid, where_: OpenWhere) -> bool {
        let id = ChatId::from_uuid(chat);
        let target = ChatTarget { chat, block: None };
        if !koru_features::ai() {
            tracing::info!(
                target: "koru::object_links",
                chat = %chat,
                "chat object not opened: Koru AI is off"
            );
            return self.say_object_reason(Key::ObjectChatNeedsAi);
        }
        if self.chat_is_listed_here(id) || self.chat_tab_showing(id).is_some() {
            return self.open_chat_where(target, where_);
        }
        let root = crate::search::gateway_root();
        if !self.bot_labels.can_ask(root.clone()) || !self.bot_labels.ask(id, root) {
            return self.open_chat_where(target, where_);
        }
        // Followed again while held: the latest door is the one meant.
        match self
            .object_links
            .held
            .iter_mut()
            .find(|held| held.chat == id)
        {
            Some(held) => held.where_ = where_,
            None => self
                .object_links
                .held
                .push(HeldChatObject { chat: id, where_ }),
        }
        tracing::debug!(
            target: "koru::object_links",
            chat = %chat,
            "chat object held: asking whether this device has it"
        );
        false
    }

    /// **Open what was held while the window asked where a chat is.** Found:
    /// it opens through the door it was asked by, and a chat of another
    /// profile is handed to a window of that profile by the chat view, as
    /// any chat is. *Not found*: the reason, said, and no tab. In Trash (a
    /// Bot's conversation): what a link to it says. A read that did not
    /// answer opens it as a link does, so an outage and a refusal stay
    /// different messages. `true` when the window owes a repaint.
    pub(super) fn open_held_chat_objects(&mut self, answered: &[(ChatId, Resolved)]) -> bool {
        if self.object_links.held.is_empty() {
            return false;
        }
        let mut changed = false;
        for (chat, resolved) in answered {
            let Some(index) = self
                .object_links
                .held
                .iter()
                .position(|held| held.chat == *chat)
            else {
                continue;
            };
            let held = self.object_links.held.remove(index);
            changed |= match resolved {
                // Switched off while the answer was on its way.
                _ if !koru_features::ai() => self.say_object_reason(Key::ObjectChatNeedsAi),
                Resolved::Known(_) if self.bot_labels.missing(*chat) => {
                    tracing::info!(
                        target: "koru::object_links",
                        chat = %chat.as_uuid(),
                        "chat object not opened: this device does not have the chat"
                    );
                    self.say_object_reason(Key::ObjectChatElsewhere)
                }
                Resolved::Trashed => {
                    self.say_link_in_trash(*chat);
                    true
                }
                Resolved::Known(_) | Resolved::Unavailable => self.open_chat_where(
                    ChatTarget {
                        chat: chat.as_uuid(),
                        block: None,
                    },
                    held.where_,
                ),
            };
        }
        changed
    }

    /// Say in one line why an object did not open. A receipt with nothing to
    /// press: the page is as it was.
    fn say_object_reason(&mut self, reason: Key) -> bool {
        self.say_object_line(t(crate::format::lang(), reason).to_owned())
    }

    /// The session host is not answering: what Koru Projects says about it
    /// everywhere else, so an outage never reads as *ended* or *elsewhere*.
    fn say_sessions_unavailable(&mut self) -> bool {
        self.say_object_line(
            koru_i18n::code::t(
                crate::format::lang(),
                koru_i18n::code::Key::SessionsUnavailable,
            )
            .to_owned(),
        )
    }

    fn say_object_line(&mut self, line: String) -> bool {
        self.toast = Some((
            koru_ui::Toast::new(line, None, std::time::Instant::now()),
            ToastPayload::None,
        ));
        true
    }
}

#[cfg(test)]
mod tests;
