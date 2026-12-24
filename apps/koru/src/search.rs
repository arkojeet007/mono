// SPDX-License-Identifier: MPL-2.0

//! The search surface, as this app's kind of view.
//!
//! The surface itself is [`koru_search_ui`] — 3,600 lines that know no node, no
//! workspace and no document, so the agent can host the same one. What is here
//! is the adapter: the `View` this app's window loop drives, and the two
//! translations only this app can do.
//!
//! ## Why a newtype rather than an `impl View` on the surface
//!
//! The orphan rule. `View` belongs to `koru-workspace-host` and `SearchSurface` to
//! `koru-search-ui`, and both are foreign here — so the impl needs a local
//! type to hang on. That turns out to be where the translations want to live
//! anyway.
//!
//! ## The two translations
//!
//! **Ids.** The surface speaks the store's; this app speaks `koru-core`'s.
//! Both are UUID newtypes, so each conversion is total — but *which* uuid goes
//! where is app knowledge, and it used to be ten conversions buried inside the
//! surface's `request_open`.
//!
//! **Where a result opens.** The result's profile/workspace are search-time
//! metadata, not a document route. A document result becomes stable
//! `NavigationTarget::Document` identity; the shell asks Store for its current
//! location and reads current Trash state there. A workspace-level result keeps
//! its profile/workspace because that workspace itself is the destination.

use std::sync::Arc;

use koru_core::{NodeId, ProfileId, WorkspaceId};
use koru_window::WindowRequest;
use koru_workspace_host::{PaneRequest, SearchTargetDisposition, View};

/// Host adapter for the shared search surface.
pub(crate) struct SearchSurface {
    surface: koru_search_ui::LauncherSurface,
    /// Whose standing queues were offered, to open one as its page.
    home: Option<(ProfileId, WorkspaceId)>,
    /// What was last handed to the surface, so an unchanged window hands it
    /// nothing.
    fed: Option<Feed>,
}

/// What the surface shows that only the window knows.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Feed {
    pub places: Vec<koru_search_ui::Place>,
    /// What each New tile starts; `None` offers no tiles and no commands.
    pub defaults: Option<koru_search_ui::NewDefaults>,
    /// The pins: what each is called, the document, its workspace, and
    /// whether it shows its title.
    pub pins: Vec<(String, koru_core::DocumentId, WorkspaceId, bool)>,
    /// The files on disk this window opened lately, most recent first.
    pub files: Vec<koru_search_ui::DirectoryRecent>,
}

/// What a person chose, for the window to do. Where it opens travels beside
/// it: see [`SearchSurface::take_chosen`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Choice {
    /// Something the shell finds the place of, as a link to it would.
    Ask(PaneRequest),
    /// A Bot, and the workspace its tab belongs in when that was said.
    Bot {
        bot: uuid::Uuid,
        workspace: Option<WorkspaceId>,
    },
    /// A project, to be shown in its view.
    Project(koru_session_protocol::ProjectId),
    /// A page of Settings, by its token.
    Settings(String),
    /// A shell or an agent that is running.
    Session(koru_session_protocol::SessionId),
    /// A shell or an agent started before, by its profile's key and the
    /// folder it was started in.
    Terminal {
        key: String,
        folder: Option<String>,
    },
    New {
        item: koru_search_ui::NewItem,
        words: Option<String>,
    },
    Create(koru_search_ui::Create),
    /// Something pasted, and what it becomes.
    Pasted {
        pasted: Arc<koru_search_ui::Pasted>,
        into: koru_search_ui::PastedUse,
        note: String,
    },
    /// A chat that was started outside Koru, with files.
    ChatWith {
        words: Option<String>,
        send: bool,
        attached: koru_agent_wire::Attached,
    },
    /// Do not go on saving what was pasted.
    StopSaving,
    Command(koru_search_ui::Command),
    /// The list of open tabs.
    OpenTabs,
    /// The Library's Home: the cards of the workspace's top level.
    LibraryHome,
}

impl Choice {
    /// Whether it can be put beside what is open. Settings is one tab, a
    /// running terminal is where it is, a project is in the sidebar, and the
    /// rest open no page.
    pub(crate) fn has_a_place(&self) -> bool {
        use koru_search_ui::Command;
        !matches!(
            self,
            Self::Settings(_)
                | Self::Session(_)
                | Self::Project(_)
                | Self::OpenTabs
                | Self::New {
                    item: koru_search_ui::NewItem::Bot,
                    ..
                }
                | Self::Command(Command::NewBot | Command::Import)
        )
    }

    /// Whether another window can open on it: all but what belongs to this
    /// one.
    pub(crate) fn has_a_window(&self) -> bool {
        !matches!(self, Self::OpenTabs | Self::Session(_) | Self::Project(_))
    }
}

impl SearchSurface {
    /// The host's reason folder search cannot answer — see
    /// [`koru_search_ui::LauncherSurface::set_directory_warning`].
    pub(crate) fn set_directory_warning(&mut self, warning: Option<String>) {
        self.surface.set_directory_warning(warning);
    }
    /// The query box and its engine — see
    /// [`koru_search_ui::LauncherSurface::dictation_field`]. Forwarded rather
    /// than inherited, because this newtype inherits nothing.
    #[cfg(test)]
    pub(crate) fn dictation_field(
        &mut self,
    ) -> (&mut koru_ui::TextInput, &mut koru_draw::text::TextEngine) {
        self.surface.dictation_field()
    }

    /// Route through the surface so committing a query also refreshes results.
    pub(crate) fn dictate(&mut self, action: &koru_dictation::DictationAction) -> bool {
        match action {
            koru_dictation::DictationAction::Begin { .. } => self.surface.begin_dictation(),
            koru_dictation::DictationAction::Update { text, .. } => {
                self.surface.update_dictation(text.as_str());
                true
            }
            koru_dictation::DictationAction::Commit { text, .. } => {
                self.surface.commit_dictation(text.as_str());
                true
            }
            koru_dictation::DictationAction::Cancel { .. } => {
                self.surface.cancel_dictation();
                true
            }
        }
    }

    pub(crate) fn new() -> Self {
        Self::over(koru_search_ui::LauncherSurface::new_at(gateway_root()))
    }

    pub(crate) fn for_workspace(profile: ProfileId, workspace: WorkspaceId, name: String) -> Self {
        let mut surface = koru_search_ui::LauncherSurface::for_workspace_at(
            store_profile(profile),
            store_workspace(workspace),
            name,
            gateway_root(),
        );
        surface.enable_directory_results();
        Self::over(surface)
    }

    fn over(surface: koru_search_ui::LauncherSurface) -> Self {
        Self {
            surface,
            home: None,
            fed: None,
        }
    }

    /// This surface is part of the window: the page of a New Tab, or the
    /// panel over it.
    pub(crate) fn host_in_app(&mut self, frame: koru_search_ui::LauncherFrame) {
        self.surface
            .set_host(Box::new(crate::mainview::launcher::host::WindowHost));
        self.surface.host_in_app(frame);
    }

    /// The page is in front again.
    pub(crate) fn revisit(&mut self) {
        self.surface.revisit();
    }

    pub(crate) fn resume(&mut self) {
        self.surface.resume();
    }

    /// Put `text` in the query as though it had been typed, and search.
    pub(crate) fn type_query(&mut self, text: &str) {
        self.surface.commit_dictation(text);
    }

    /// Hand over what the window knows, when it has changed. `home` is the
    /// profile and workspace the window is on.
    pub(crate) fn feed(&mut self, home: Option<(ProfileId, WorkspaceId)>, feed: &Feed) -> bool {
        self.home = home;
        if self.fed.as_ref() == Some(feed) {
            return false;
        }
        self.surface.set_places(feed.places.clone());
        self.surface.set_new_defaults(feed.defaults.clone());
        let pins: Vec<_> = feed
            .pins
            .iter()
            .map(|(name, document, workspace, title)| {
                (
                    name.clone(),
                    koru_store_core::ids::DocumentId::from_uuid(document.as_uuid()),
                    store_workspace(*workspace),
                    *title,
                )
            })
            .collect();
        self.surface.set_pinned(&pins);
        self.surface.set_directory_recents(feed.files.clone());
        self.fed = Some(feed.clone());
        true
    }

    /// What was chosen since the last call, once, and where it was asked for.
    pub(crate) fn take_chosen(&mut self) -> Option<(Choice, koru_search_ui::Disposition)> {
        use koru_search_ui::LauncherAction;
        if let Some(action) = self.surface.take_action() {
            return match action {
                LauncherAction::New {
                    item,
                    words,
                    disposition,
                } => Some((Choice::New { item, words }, disposition)),
                LauncherAction::Create {
                    create,
                    disposition,
                } => Some((Choice::Create(create), disposition)),
                LauncherAction::Pasted {
                    pasted,
                    into,
                    note,
                    disposition,
                } => Some((Choice::Pasted { pasted, into, note }, disposition)),
                LauncherAction::StopSaving => Some((
                    Choice::StopSaving,
                    koru_search_ui::Disposition::CurrentWindow,
                )),
                LauncherAction::Command {
                    command,
                    disposition,
                } => Some((Choice::Command(command), disposition)),
                LauncherAction::Recent { item, disposition } => {
                    Some((recent_choice(item, disposition)?, disposition))
                }
                // Only asked where no window says: this one has a profile and
                // a workspace, and waits for nothing on its way.
                LauncherAction::Destination { .. }
                | LauncherAction::SetUp
                | LauncherAction::SendAgain { .. }
                | LauncherAction::ThrowAway { .. } => None,
                LauncherAction::OpenTabs => {
                    Some((Choice::OpenTabs, koru_search_ui::Disposition::CurrentWindow))
                }
            };
        }
        // A match in the workspace's folders on disk opens here, at what was
        // searched for.
        if let Some(selection) = self.surface.take_directory_target() {
            return Some((
                Choice::Ask(PaneRequest::OpenDirectoryTarget {
                    workspace: WorkspaceId::from_uuid(selection.workspace.as_uuid()),
                    target: selection.target,
                    kind: selection.kind,
                    match_text: selection.match_text,
                }),
                koru_search_ui::Disposition::CurrentWindow,
            ));
        }
        let target = self.surface.take_target()?;
        let disposition = disposition_of(&target);
        let koru_search_ui::Target::Place { id, .. } = target else {
            return Some((Choice::Ask(pane_request(target)?), disposition));
        };
        let choice = if let Some(bot) = place_after(&id, BOT_PREFIX) {
            Choice::Bot {
                bot,
                workspace: None,
            }
        } else if let Some(session) = place_after(&id, SESSION_PREFIX) {
            Choice::Session(session)
        } else if let Some(project) = place_after(&id, PROJECT_PREFIX) {
            Choice::Project(project)
        } else if let Some(token) = id.strip_prefix(SETTINGS_PREFIX) {
            Choice::Settings(token.to_owned())
        } else if id == LIBRARY_HOME {
            Choice::LibraryHome
        } else {
            let (profile, workspace) = self.home?;
            Choice::Ask(PaneRequest::Navigate {
                target: koru_workspace_host::NavigationTarget::TaskQueue {
                    profile,
                    workspace,
                    bucket: queue_of(&id)?,
                },
                match_text: None,
                disposition: host_disposition(disposition),
            })
        };
        Some((choice, disposition))
    }

    /// Where `command` is on this surface.
    pub(crate) fn place_of(
        &self,
        command: koru_search_ui::Command,
    ) -> Option<koru_draw::geometry::Rect> {
        self.surface.place_of(command)
    }

    /// Whether nothing is typed.
    pub(crate) fn query_is_empty(&self) -> bool {
        self.surface.query_is_empty()
    }

    /// What was typed has been made into something: an empty box again.
    pub(crate) fn clear_words(&mut self) {
        self.surface.clear_words();
    }

    /// Whether `pasted` is what stands beside the words here.
    pub(crate) fn holds(&self, pasted: &Arc<koru_search_ui::Pasted>) -> bool {
        self.surface.holds(pasted)
    }

    /// Hold it, as after a paste.
    #[cfg(test)]
    pub(crate) fn attach(&mut self, pasted: koru_search_ui::Pasted) {
        self.surface.attach(pasted);
    }

    #[cfg(test)]
    pub(crate) fn pasted(&self) -> Option<Arc<koru_search_ui::Pasted>> {
        self.surface.attached().cloned()
    }

    #[cfg(test)]
    pub(crate) fn warning(&self) -> Option<&str> {
        self.surface.host_warning()
    }

    #[cfg(test)]
    pub(crate) fn is_saving(&self) -> bool {
        self.surface.is_saving()
    }

    pub(crate) fn set_progress(&mut self, progress: Option<koru_search_ui::Progress>) {
        self.surface.set_progress(progress);
    }

    pub(crate) fn set_warning(&mut self, warning: Option<String>) {
        self.surface.set_host_warning(warning);
    }

    /// When Recent was last cleared, and whose.
    pub(crate) fn recents_cleared(&self) -> Option<(ProfileId, i64)> {
        self.surface
            .recents_cleared()
            .map(|(profile, at)| (ProfileId::from_uuid(profile.as_uuid()), at))
    }

    /// What it says to a screen reader, and where the keyboard is in it.
    pub(crate) fn spoken(&self) -> (Vec<koru_draw::el::SemNode>, koru_draw::el::Key) {
        (self.surface.semantics(), self.surface.semantic_focus())
    }

    pub(crate) fn spoken_revision(&self) -> u64 {
        self.surface.semantics_revision()
    }

    pub(crate) fn focus_semantic(&mut self, key: koru_draw::el::Key) -> bool {
        self.surface.focus_semantic(key)
    }

    pub(crate) fn press_semantic(&mut self, key: koru_draw::el::Key) -> bool {
        self.surface.press_semantic(key)
    }

    pub(crate) fn draw_modal(
        &mut self,
        scene: &mut vello::Scene,
        root: vello::kurbo::Affine,
        viewport: (f32, f32),
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        koru_search_ui::SearchModal::new(viewport).draw(
            &mut self.surface,
            scene,
            root,
            caret_on,
            pointer,
        );
    }

    pub(crate) fn resume_in_workspace(
        &mut self,
        profile: ProfileId,
        workspace: WorkspaceId,
        name: String,
    ) {
        self.surface
            .resume_in_workspace(store_profile(profile), store_workspace(workspace), name);
        self.surface.enable_directory_results();
    }

    /// Which workspace this surface is scoped to, in *this app's* ids.
    ///
    /// Asked when a search window is closed and reopened, so the scope survives
    /// — and converted back here, because the surface answers in the store's.
    ///
    /// **`cfg(test)` because only `mainview/tests.rs` asks.** The container
    /// keeps the scope by holding the surface itself (`retained_search`), so
    /// nothing in the shipping path needs to read it back; the test is what
    /// checks that reopening does not silently drop it. Note that the *surface*
    /// cannot do this — a `#[cfg(test)]` item does not exist for another crate,
    /// which is exactly why `koru_search_ui::workspace_scope` is unconditional.
    #[cfg(test)]
    pub(crate) fn workspace_scope(&self) -> Option<(ProfileId, WorkspaceId)> {
        self.surface.workspace_scope().map(|(profile, workspace)| {
            (
                ProfileId::from_uuid(profile.as_uuid()),
                WorkspaceId::from_uuid(workspace.as_uuid()),
            )
        })
    }
}

// ------------------------------------------------------------- the two halves

fn store_profile(id: ProfileId) -> koru_store_core::ids::ProfileId {
    koru_store_core::ids::ProfileId::from_uuid(id.as_uuid())
}

fn store_workspace(id: WorkspaceId) -> koru_store_core::ids::WorkspaceId {
    koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid())
}

const QUEUE_PREFIX: &str = "queue:";

/// The standing queues search offers, and the word each is named by in a
/// place id.
const QUEUES: [(
    &str,
    koru_core::tasks::Bucket,
    crate::panes::explore::rail::Bucket,
); 4] = {
    use crate::panes::explore::rail::Bucket as Shown;
    use koru_core::tasks::Bucket;
    [
        ("today", Bucket::Today, Shown::Today),
        ("next", Bucket::Next, Shown::Next),
        ("upcoming", Bucket::Upcoming, Shown::Upcoming),
        ("later", Bucket::Later, Shown::Later),
    ]
};

/// What each kind of place's id begins with; which one follows.
const BOT_PREFIX: &str = "bot:";
const SESSION_PREFIX: &str = "session:";
const PROJECT_PREFIX: &str = "project:";
const SETTINGS_PREFIX: &str = "settings:";
/// The Library's Home, the one place of its kind.
const LIBRARY_HOME: &str = "library:home";

/// **Home is a place a person looks for by name** (the user, 2026-12-20):
/// with the last tab now leaving a New Tab, this and the Library's heading
/// are the ways to it.
pub(crate) fn library_home_place(workspace: WorkspaceId) -> koru_search_ui::Place {
    koru_search_ui::Place {
        id: LIBRARY_HOME.to_owned(),
        workspace: Some(store_workspace(workspace)),
        detail: String::new(),
        name: koru_i18n::t(crate::format::lang(), koru_i18n::Key::HomeTitle).to_owned(),
        glyph: koru_draw::icons::HOUSE,
        face: None,
    }
}

fn place_after<T: std::str::FromStr>(id: &str, prefix: &str) -> Option<T> {
    id.strip_prefix(prefix)?.parse().ok()
}

/// **Today, Next, Upcoming and Later are lists to the person looking for
/// them**, and they are in no index: they are pages this app computes.
pub(crate) fn queue_places(workspace: WorkspaceId) -> impl Iterator<Item = koru_search_ui::Place> {
    use crate::panes::explore::rail;
    QUEUES
        .into_iter()
        .map(move |(word, bucket, shown)| koru_search_ui::Place {
            id: format!("{QUEUE_PREFIX}{word}"),
            workspace: Some(store_workspace(workspace)),
            detail: String::new(),
            name: rail::bucket_label(shown).to_owned(),
            glyph: rail::bucket_glyph(bucket),
            face: None,
        })
}

/// A Bot lives in the Bots engine, not the Store's index, and a person looks
/// for it by its name (2026-11-23).
pub(crate) fn bot_place(
    workspace: WorkspaceId,
    bot: uuid::Uuid,
    name: String,
    face: u8,
) -> koru_search_ui::Place {
    koru_search_ui::Place {
        id: format!("{BOT_PREFIX}{bot}"),
        workspace: Some(store_workspace(workspace)),
        detail: String::new(),
        name,
        glyph: koru_draw::icons::ROBOT,
        face: Some(face),
    }
}

/// A shell or an agent that is running. It belongs to no workspace.
pub(crate) fn session_place(
    session: koru_session_protocol::SessionId,
    name: String,
    glyph: char,
) -> koru_search_ui::Place {
    koru_search_ui::Place {
        id: format!("{SESSION_PREFIX}{session}"),
        workspace: None,
        detail: koru_i18n::t(koru_i18n::current(), koru_i18n::Key::LchRunning).to_owned(),
        name,
        glyph,
        face: None,
    }
}

/// A project the window's workspace shows.
pub(crate) fn project_place(
    workspace: WorkspaceId,
    project: koru_session_protocol::ProjectId,
    name: String,
) -> koru_search_ui::Place {
    koru_search_ui::Place {
        id: format!("{PROJECT_PREFIX}{project}"),
        workspace: Some(store_workspace(workspace)),
        detail: koru_i18n::t(koru_i18n::current(), koru_i18n::Key::TerminalDetailProject)
            .to_owned(),
        name,
        glyph: koru_draw::icons::CUBE,
        face: None,
    }
}

/// A page of Settings, named *Settings · Editor*.
pub(crate) fn settings_place(page: koru_settings_ui::FoundPage) -> koru_search_ui::Place {
    koru_search_ui::Place {
        id: format!("{SETTINGS_PREFIX}{}", page.token()),
        workspace: None,
        detail: String::new(),
        name: page.title(koru_i18n::current()),
        glyph: koru_draw::icons::GEAR,
        face: None,
    }
}

/// The queue a place id names.
fn queue_of(id: &str) -> Option<koru_core::tasks::Bucket> {
    let word = id.strip_prefix(QUEUE_PREFIX)?;
    QUEUES
        .into_iter()
        .find(|(named, ..)| *named == word)
        .map(|(_, bucket, _)| bucket)
}

/// What the app should do about a result the person chose.
///
/// `None` when the target names a node this app cannot parse — the same shape
/// the surface's own refusals have: a navigation that cannot be performed is
/// declined rather than performed somewhere arbitrary.
pub(crate) fn pane_request(target: koru_search_ui::Target) -> Option<PaneRequest> {
    let (profile, workspace, document, node, match_text, disposition) = match target {
        koru_search_ui::Target::Store {
            profile,
            workspace,
            document,
            node,
            trashed: _,
            match_text,
            disposition,
        } => (profile, workspace, document, node, match_text, disposition),
        // This app's own places are opened before it comes to this
        // (`take_chosen`).
        koru_search_ui::Target::Place { .. } => return None,
        koru_search_ui::Target::Chat { chat, block, .. } => {
            return Some(PaneRequest::OpenChatLink {
                chat: chat.to_string(),
                block: (!block.as_uuid().is_nil()).then(|| block.to_string()),
            });
        }
        // A list opens as its page in Tasks. An id this app cannot parse is
        // a refusal, never the workspace instead.
        koru_search_ui::Target::List {
            profile,
            workspace,
            list,
            disposition,
        } => {
            // The Inbox is the tasks in no list, which show among the queues.
            if list == "inbox" {
                return Some(PaneRequest::Navigate {
                    target: koru_workspace_host::NavigationTarget::TaskQueue {
                        profile: ProfileId::from_uuid(profile.as_uuid()),
                        workspace: WorkspaceId::from_uuid(workspace.as_uuid()),
                        bucket: koru_core::tasks::Bucket::Later,
                    },
                    match_text: None,
                    disposition: host_disposition(disposition),
                });
            }
            let Some(list) = koru_core::ids::ListId::parse(&list) else {
                koru_workspace_host::search_debug!(
                    "[Koru][search-open][pid={}] target rejected: unparseable list id",
                    std::process::id()
                );
                return None;
            };
            return Some(PaneRequest::Navigate {
                target: koru_workspace_host::NavigationTarget::TaskList {
                    profile: ProfileId::from_uuid(profile.as_uuid()),
                    workspace: WorkspaceId::from_uuid(workspace.as_uuid()),
                    list,
                },
                match_text: None,
                disposition: host_disposition(disposition),
            });
        }
        // A task opens in Tasks, on the page where it is now.
        koru_search_ui::Target::Task {
            document,
            node,
            match_text,
            disposition,
            ..
        } => {
            let Some(node) = NodeId::parse(&node) else {
                koru_workspace_host::search_debug!(
                    "[Koru][search-open][pid={}] target rejected: unparseable task node id",
                    std::process::id()
                );
                return None;
            };
            return Some(PaneRequest::Navigate {
                target: koru_workspace_host::NavigationTarget::Task {
                    document: koru_core::DocumentId::from_uuid(document.as_uuid()),
                    node,
                },
                match_text,
                disposition: host_disposition(disposition),
            });
        }
    };
    let document = document.map(|id| koru_core::DocumentId::from_uuid(id.as_uuid()));
    // The index stores a node id as a string, because it has no type for one.
    // A value this app cannot parse is a refusal, not a `None`: `None` already
    // means "a hit on the document's title", which lands somewhere real.
    let node = match node.as_deref() {
        None => None,
        Some(raw) => match NodeId::parse(raw) {
            Some(id) => Some(id),
            None => {
                koru_workspace_host::search_debug!(
                    "[Koru][search-open][pid={}] target rejected: unparseable node id",
                    std::process::id()
                );
                return None;
            }
        },
    };
    let target = match document {
        Some(document) => koru_workspace_host::NavigationTarget::Document { document, node },
        None => koru_workspace_host::NavigationTarget::Workspace {
            profile: ProfileId::from_uuid(profile.as_uuid()),
            workspace: WorkspaceId::from_uuid(workspace.as_uuid()),
        },
    };
    Some(PaneRequest::Navigate {
        target,
        match_text,
        disposition: host_disposition(disposition),
    })
}

/// Something opened before, opened again: where it is now is found the way a
/// link to it is. `None` for an id this app cannot read.
fn recent_choice(
    item: koru_api_client::RecentItem,
    disposition: koru_search_ui::Disposition,
) -> Option<Choice> {
    use koru_api_client::RecentKind;
    use koru_workspace_host::NavigationTarget;
    let profile = ProfileId::from_uuid(item.profile_id.as_uuid());
    let workspace = item
        .workspace_id
        .map(|id| WorkspaceId::from_uuid(id.as_uuid()));
    let document = |id: &str| {
        uuid::Uuid::parse_str(id)
            .ok()
            .map(koru_core::DocumentId::from_uuid)
    };
    let target = match item.kind {
        RecentKind::Document | RecentKind::Canvas => NavigationTarget::Document {
            document: document(&item.target_id)?,
            node: None,
        },
        RecentKind::Task => NavigationTarget::Task {
            document: document(&item.target_id)?,
            node: NodeId::parse(item.sub_id.as_deref()?)?,
        },
        // The Inbox is the tasks in no list, which show among the queues.
        RecentKind::TaskList if item.target_id == "inbox" => NavigationTarget::TaskQueue {
            profile,
            workspace: workspace?,
            bucket: koru_core::tasks::Bucket::Later,
        },
        RecentKind::TaskList => NavigationTarget::TaskList {
            profile,
            workspace: workspace?,
            list: koru_core::ids::ListId::parse(&item.target_id)?,
        },
        RecentKind::Chat => {
            return Some(Choice::Ask(PaneRequest::OpenChatLink {
                chat: item.target_id,
                block: None,
            }));
        }
        RecentKind::Bot => {
            return Some(Choice::Bot {
                bot: uuid::Uuid::parse_str(&item.target_id).ok()?,
                workspace,
            });
        }
        RecentKind::Settings => return Some(Choice::Settings(item.target_id)),
        RecentKind::Shell | RecentKind::AgentTerminal => {
            return Some(Choice::Terminal {
                key: item.target_id,
                folder: item.sub_id,
            });
        }
    };
    Some(Choice::Ask(PaneRequest::Navigate {
        target,
        match_text: None,
        disposition: host_disposition(disposition),
    }))
}

fn disposition_of(target: &koru_search_ui::Target) -> koru_search_ui::Disposition {
    match target {
        koru_search_ui::Target::Store { disposition, .. }
        | koru_search_ui::Target::List { disposition, .. }
        | koru_search_ui::Target::Task { disposition, .. }
        | koru_search_ui::Target::Chat { disposition, .. }
        | koru_search_ui::Target::Place { disposition, .. } => *disposition,
    }
}

pub(crate) fn host_disposition(
    disposition: koru_search_ui::Disposition,
) -> SearchTargetDisposition {
    match disposition {
        // Only a surface hosted in the app asks for a split, and the window
        // answers that one itself.
        koru_search_ui::Disposition::CurrentWindow | koru_search_ui::Disposition::Split => {
            SearchTargetDisposition::CurrentWindow
        }
        koru_search_ui::Disposition::NewWindow => SearchTargetDisposition::NewWindow,
    }
}

// ------------------------------------------------------------------ the view

impl View for SearchSurface {
    fn key(
        &mut self,
        _ws: &mut koru_core::schema::WorkspaceDoc,
        key: &winit::keyboard::Key,
        text: Option<&str>,
        mods: winit::keyboard::ModifiersState,
    ) -> bool {
        self.surface.key(key, text, mods)
    }

    fn mouse_down(
        &mut self,
        _ws: &mut koru_core::schema::WorkspaceDoc,
        x: f32,
        y: f32,
        ctrl: bool,
    ) -> bool {
        self.surface.mouse_down(x, y, ctrl)
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.surface.mouse_move(x, y)
    }

    fn mouse_up(&mut self, _ws: &mut koru_core::schema::WorkspaceDoc) -> bool {
        self.surface.mouse_up()
    }

    fn mouse_double_click(
        &mut self,
        _ws: &koru_core::schema::WorkspaceDoc,
        x: f32,
        y: f32,
    ) -> bool {
        self.surface.mouse_double_click(x, y)
    }

    fn scroll_by(&mut self, delta: winit::event::MouseScrollDelta) {
        self.surface.scroll_by(delta);
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.surface.set_viewport(w, h);
    }

    fn cursor_icon(&self) -> winit::window::CursorIcon {
        self.surface.cursor_icon()
    }

    /// **Both no-ops, and that is the point.** A document changing underneath
    /// this pane, or being replaced entirely, is nothing to a list of results
    /// over an HTTP query. They were no-ops before the extraction too; what is
    /// new is that the surface no longer has to be handed a document to ignore.
    fn adopt(&mut self, _ws: &koru_core::schema::WorkspaceDoc) {}
    fn reseat(&mut self, _ws: &koru_core::schema::WorkspaceDoc) {}

    fn invalidate(&mut self) {
        self.surface.invalidate();
    }

    fn maintenance_deadline(&self) -> Option<std::time::Instant> {
        self.surface.maintenance_deadline()
    }

    fn maintain(
        &mut self,
        _ws: &mut koru_core::schema::WorkspaceDoc,
        now: std::time::Instant,
    ) -> bool {
        self.surface.maintain(now)
    }

    fn animating(&self) -> bool {
        self.surface.animating()
    }

    fn draw(
        &mut self,
        scene: &mut vello::Scene,
        _workspace: &koru_workspace::Workspace,
        _images: &koru_draw::ImageCache,
        root: vello::kurbo::Affine,
        caret_on: bool,
        pointer: (f32, f32),
    ) {
        self.surface.draw(scene, root, caret_on, pointer);
    }

    fn is_global_search(&self) -> bool {
        self.surface.is_global_search()
    }

    fn take_window_request(&mut self) -> Option<WindowRequest> {
        self.surface.take_window_request()
    }
}

/// `--root`, when this launch was given one.
///
/// **Read here rather than handed down from `App`.** The surface is built by
/// `MainView`, which has no `App` above it and no store connection of its own —
/// and argv does not change, so one reading is as good as another. What matters
/// is that the overlay queries the same store the window's documents came from;
/// a shared-store overlay in a rooted window returns hits from workspaces that
/// window cannot open, which reads as a broken index rather than as the wrong
/// store. The @ mention picker's `EntitySearch` reads here too — it answers the
/// same question with the same stakes.
pub(crate) fn gateway_root() -> Option<std::path::PathBuf> {
    koru_workspace_host::cli::root_from_args()
}

#[cfg(test)]
mod tests;
