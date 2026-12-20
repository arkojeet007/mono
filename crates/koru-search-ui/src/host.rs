// SPDX-License-Identifier: MPL-2.0

//! What a host hands the surface, and what the surface hands back.

use crate::*;

/// A result the person chose, in the ids the store minted.
///
/// **What the index said, and nothing about how a host opens it.** Turning this
/// into a document, a node and a tab is the host's, and the two hosts do it
/// differently — see the module note.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Target {
    Store {
        profile: ProfileId,
        workspace: WorkspaceId,
        /// Which document the hit is in. `None` is a workspace-level match — a hit
        /// on the workspace's own name — which has nothing more to open.
        document: Option<DocumentId>,
        /// The node within that document, as the index stores it. `None` for a hit
        /// on a document's **title**, which is mirrored from the manifest listing
        /// rather than read from a node in anybody's tree.
        node: Option<String>,
        /// Whether the document is in the bin. A host that shows a Trash screen
        /// opens that instead; one that does not may ignore it.
        ///
        /// **Not a "trash root".** The store's model has no such node — trash is a
        /// flag on the manifest entry, so it is a property of the document — and
        /// what a host keys its bin rows by is the host's business.
        trashed: bool,
        /// Authored evidence from the selected result, for placing a caret or a
        /// transient flash. Never used to find anything.
        match_text: Option<String>,
        disposition: Disposition,
    },
    /// A task list, to be opened as its page in Tasks.
    List {
        profile: ProfileId,
        workspace: WorkspaceId,
        /// The list's id in storage form. A string because this crate names
        /// no list model; the host parses it and refuses what does not parse.
        list: String,
        disposition: Disposition,
    },
    /// A task, to be opened **in Tasks, on the page where it is now** — which
    /// the host decides from the task as it is when it is opened, never from
    /// the hit. `document` and `node` are where the task is written, which is
    /// also where a host falls back to when the task is gone.
    Task {
        profile: ProfileId,
        workspace: WorkspaceId,
        document: DocumentId,
        /// The task's node: the hit's own, or the root of a page that is
        /// itself a task.
        node: String,
        match_text: Option<String>,
        disposition: Disposition,
    },
    Chat {
        chat: ChatId,
        message: MessageId,
        block: MessageBlockId,
        /// The profile the chat belongs to (AI schema 13), so a host that
        /// searched every profile opens it in that profile's window. `None`
        /// from an older service, or for a chat it has not placed yet.
        profile: Option<ProfileId>,
        disposition: Disposition,
    },
    /// One of the host's own places, by the id the host gave it.
    Place {
        id: String,
        disposition: Disposition,
    },
}

/// Where what was chosen should open.
///
/// Carried on the target rather than inferred by the host from keyboard state:
/// the mouse and the keyboard entry points produce the same object, and a host
/// stays independent of this surface's key bindings.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Disposition {
    CurrentWindow,
    /// Beside what is open. Only from a surface inside the app's window
    /// ([`host_in_app`](crate::LauncherSurface::host_in_app)).
    Split,
    NewWindow,
}

/// **A place the host can open that is in no index**: a running shell, a Bot,
/// one of a task app's standing queues, a settings page. The host names it and
/// the surface hands back the `id` it was given ([`Target::Place`]), knowing
/// nothing of what it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The host's own name for it, returned untouched when it is chosen.
    pub id: String,
    /// The workspace it belongs to: offered while that workspace is searched.
    /// `None` is offered everywhere.
    pub workspace: Option<WorkspaceId>,
    pub name: String,
    /// What it is, at the end of its row: *Running*, *Settings*. Empty for a
    /// place whose name says it.
    pub detail: String,
    pub glyph: char,
    /// **A face instead of the glyph** (`koru_draw::face`): a Bot is a place
    /// a person looks for by name, and its face is how they know it
    /// (2026-11-23). Drawn with the place's name as its initial.
    pub face: Option<u8>,
}

/// **What only a host can answer**: the crates that know settings pages and
/// terminal profiles are ones this surface does not link.
///
/// Both are asked while typing, so an answer reads what is in memory.
pub trait LauncherHost: Send {
    /// The settings pages `query` is about, by their names or by the settings
    /// on them.
    fn settings(&self, query: &str) -> Vec<Place>;

    /// The name of something opened before whose title the gateway does not
    /// know: a settings page, a terminal profile. `None` leaves it out of
    /// Recent, as something that no longer exists.
    fn recent_name(&self, item: &RecentItem) -> Option<String>;
}

/// What the New tiles start when nobody chooses otherwise, in words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewDefaults {
    /// The list a new task goes to.
    pub task_list: String,
    pub shell: String,
    /// `None` while no agent's command is set up on this computer.
    pub agent_terminal: Option<String>,
}

/// Something the person asked the host to start or to open that is not a
/// search result. Taken once with
/// [`take_action`](crate::LauncherSurface::take_action).
#[derive(Clone, Debug, PartialEq)]
pub enum LauncherAction {
    /// A New tile, or its chord. `words` is what was typed, for a chat's
    /// message box: never sent by itself.
    New {
        item: NewItem,
        words: Option<String>,
        disposition: Disposition,
    },
    /// Something made from the typed words.
    Create {
        create: Create,
        disposition: Disposition,
    },
    /// Something pasted, and what it is to become. It stays held until
    /// [`clear_words`](crate::LauncherSurface::clear_words) says that it did.
    Pasted {
        pasted: std::sync::Arc<Pasted>,
        into: PastedUse,
        /// What was written about it; may be empty.
        note: String,
        disposition: Disposition,
    },
    Command {
        command: Command,
        disposition: Disposition,
    },
    /// Something opened before, opened again.
    Recent {
        item: RecentItem,
        disposition: Disposition,
    },
    /// The list of open tabs.
    OpenTabs,
    /// New things go to this workspace from now on. Nothing was started: the
    /// Launcher stays open.
    Destination {
        profile: ProfileId,
        workspace: WorkspaceId,
    },
    /// Koru has no profile yet, and the person wants to make one.
    SetUp,
    /// Open the chat again that these words were for ([`NotSent`]).
    SendAgain { id: String },
    /// Delete them. Nothing was started: the Launcher stays open.
    ThrowAway { id: String },
    /// Stop what is being saved ([`Progress::Saving`]), as far as it can still
    /// be stopped.
    StopSaving,
}

/// What the typed words become.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Create {
    Task {
        title: String,
        /// The date at the end of the words, read in the app's language.
        due: Option<koru_when::When>,
    },
    Document {
        title: String,
    },
    /// A chat that is sent the words at once.
    Ask {
        text: String,
    },
}

/// Where `query` spells `name`: every word typed begins a word of the name,
/// whatever the case. `None` when it does not, or nothing was typed.
pub(crate) fn place_spans(
    name: &str,
    query: &str,
) -> Option<Vec<koru_store_wire::search::MatchSpan>> {
    let mut words = Vec::new();
    let mut start = None;
    for (at, ch) in name.char_indices().chain([(name.len(), ' ')]) {
        match (ch.is_alphanumeric(), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                words.push((from, &name[from..at]));
                start = None;
            }
            _ => {}
        }
    }
    let mut spans = Vec::new();
    for word in query.split(|ch: char| !ch.is_alphanumeric()) {
        if word.is_empty() {
            continue;
        }
        let wanted = word.to_lowercase();
        let (from, _) = words
            .iter()
            .find(|(_, candidate)| candidate.to_lowercase().starts_with(&wanted))?;
        let len: usize = name[*from..]
            .chars()
            .take(word.chars().count())
            .map(char::len_utf8)
            .sum();
        spans.push(koru_store_wire::search::MatchSpan {
            start: *from,
            end: from + len,
        });
    }
    (!spans.is_empty()).then_some(spans)
}
