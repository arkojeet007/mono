// SPDX-License-Identifier: MPL-2.0

//! **One search surface, hostable by anything that can open a window.**
//!
//! A dedicated window, an in-app overlay, and — next — the agent's global
//! overlay, all the same type. What makes that possible is the dependency list
//! in `Cargo.toml`: no node model, no workspace, no shell, no editor. Check it
//! rather than believing this sentence.
//!
//! ## It speaks the store's ids, and nothing converts here
//!
//! Every id in and out is `koru_store_core::ids`. The surface used to hold both
//! vocabularies at once and convert between them ten times inside
//! `request_open` — a `NodeId` for the node, a `NodeId` built from a
//! *document*'s uuid for the trash root, a `ProfileId` in each of two crates.
//! All of that is app knowledge: how a host addresses a document, and what its
//! Trash screen keys its rows by. It moved out to the host's adapter, and what
//! is left is [`Target`] — what the *index* said, with the ids the store minted.
//!
//! ## A hit's node is a string here
//!
//! Deliberately. The store's index stores it as one, this crate has no type for
//! it, and inventing a newtype to hold a value it never dereferences would be
//! this crate learning a model it exists not to have. The host parses it into
//! whatever a node is to *it*, and refuses the navigation if it cannot.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod catalog;
mod chrome;
mod destination;
mod directory_search;
pub use directory_search::{DirectoryRecent, DirectorySelection};
mod due_picker;
mod elements;
mod entity_search;
mod filters;
mod home;
mod host;
mod input;
mod menus;
mod metrics;
mod modal;
mod mode;
mod offer;
mod pasted;
mod pending;
mod reader;
mod results;
mod row_text;
mod scope;
mod session;
mod start;
mod state;
mod stops;
mod store;
mod surface;
mod view;

use catalog::Catalog;
pub use entity_search::{EntityDocument, EntitySearch, EntitySearchUpdate, EntityWorkspace};
use host::place_spans;
pub use host::{Create, Disposition, LauncherAction, LauncherHost, NewDefaults, Place, Target};
pub use koru_clipboard::PngBitmap;
use menus::{PROFILE_PICKER, sort_glyph, sort_name};
pub use metrics::SURFACE_RADIUS;
use metrics::*;
pub use modal::SearchModal;
pub use mode::{LauncherFrame, PopoverMode, SearchFieldState, ViewMode};
/// **The line about pictures and scans, for a host that shows it elsewhere**:
/// an import's summary words its line, and a download started there its
/// progress, with the sentences and answers the line in search uses (OCR Plan
/// 3.3). Pure wording over the Store's `ReaderState`; nothing here dials.
pub use offer::{LineAction, LineView, import_summary, install_line};
pub use pasted::{Pasted, PastedUse};
use pasted::{PastedRow, Reading};
pub use pending::{NotSent, Progress};
#[cfg(test)]
use reader::SearchReadResponse;
use reader::{SearchReadKind, SearchReadResult, SearchReader};
use results::{ai_display_hit, relative_age};
use scope::SearchScope;
use session::*;
use start::Offered;
pub use start::{Command, NewItem};
pub use state::persist_choices_in;
use state::{
    DEFAULT_SORT, FilterState, SearchMenu, drop_hidden_kinds, hit_key, keep_top_hit_per_target,
};
use stops::Stop;

use koru_ai_core::{ChatId, MessageBlockId, MessageId};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use koru_draw::{icons, scene, split_leading_emoji, theme};
use koru_store_core::ids::{DocumentId, ProfileId, WorkspaceId};
// **The store's vocabulary, not the app's.** These used to come from
// the app's own search crate, since deleted: an index it owned became an
// index the Koru Store owns, and these are what crosses the wire from it.
use koru_api_client::{RecentItem, RecentKind, RecentQuery, SearchHit, SearchPage, SearchQuery};
use koru_store_wire::search::{
    Lifecycle, LifecycleFilter, SearchFacet, SearchFacets, SearchSort, field,
};
use koru_ui::highlighted_text::Span;
use koru_ui::profile_picker;
use koru_ui::text_input::{InputStyle, TextInput};
use koru_ui::{ExitList, PopoverAlign, PopoverShell, Tooltip, TooltipContent};
use koru_window::WindowRequest;
use vello::Scene;
use vello::kurbo::Affine;
use vello::peniko::Fill;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::CursorIcon;

/// Write search routing diagnostics only when `KORU_SEARCH_DEBUG` is present.
///
/// **This crate's own**, because the routing decisions it prints are this
/// crate's subject: which hit was accepted, which was refused and why, and what
/// the host was asked to open. It was `crate::search_debug!`, which meant
/// a surface could not explain its own decisions without linking a workspace.
#[macro_export]
macro_rules! search_debug {
    ($($arg:tt)*) => {
        $crate::debug::write(format_args!($($arg)*))
    };
}

pub mod debug;

/// One row of the query box's `#tag` completion.
///
/// **Folded once, when the table arrives.** A keystroke then compares
/// precomputed segments instead of folding every name again, which is what
/// keeps a popover that reopens on every character off the list of things that
/// make typing feel slow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TagCompletion {
    /// The display name, whole path included — `fun/home`.
    pub(crate) name: String,
    /// The accent token for the row's dot, or none for the default chip.
    pub(crate) color: Option<String>,
    /// Distinct nodes carrying it, binned ones already subtracted.
    pub(crate) uses: usize,
    /// [`name`](Self::name)'s folded segments, the unit the matcher compares.
    pub(crate) folded: Vec<String>,
}

pub struct LauncherSurface {
    /// Matches in the workspace's folders on disk, when the host asked for
    /// them ([`LauncherSurface::enable_directory_results`]).
    directory: directory_search::DirectoryResults,
    query: TextInput,
    page: SearchPage,
    next_cursor: Option<String>,
    include_ai: bool,
    ai_targets: HashMap<String, (ChatId, MessageId, MessageBlockId, Option<ProfileId>)>,
    /// Where the keyboard was put; [`LauncherSurface::current_stop`] says where
    /// it is.
    selected: Option<Stop>,
    /// The place in a line of several that the up and down arrows come back to.
    column: usize,
    /// How far the list is scrolled.
    scroll: f32,
    /// The target under the pointer.
    hot: Option<koru_draw::el::Key>,
    /// The surface as it was last laid out.
    laid: view::Laid,
    viewport: (f32, f32),
    engine: TextEngine,
    pointer: (f32, f32),
    scope: SearchScope,
    lifecycle: LifecycleFilter,
    /// Global search normally leaves archived workspaces out. The no-result
    /// action flips this to search exactly those live archived workspaces.
    archived_only: bool,
    /// The one-workspace scope this search was widened from, so Ctrl+Space
    /// and the scope chip can narrow it again.
    scope_home: Option<SearchScope>,
    facets: SearchFacets,
    /// Which workspaces exist and whose they are.
    ///
    /// **What replaced the `profile_id` on every hit.** The store's search has
    /// no profile — it is an authorization and query scope over *workspaces*,
    /// resolved by the caller — so the resolution happens here.
    catalog: Catalog,
    /// A global query cannot be built safely until the complete lifecycle
    /// catalog has arrived. Workspace-scoped search does not need it.
    catalog_ready: bool,
    /// The Store profile whose access scope this global search uses.
    ///
    /// **Held here rather than in `FilterState`** because a profile is the
    /// authorization boundary, not an optional result filter. The catalog
    /// resolves it to the active workspace ids sent to the Store.
    selected_profile: Option<ProfileId>,
    /// Why the last read failed, when the reason was the store rather than the
    /// query.
    ///
    /// **A store that is down must not read as "no results"**, which is a fact
    /// about what somebody wrote rather than about us.
    unavailable: Option<String>,
    /// A warning supplied by the host for a failure outside Search itself,
    /// such as being unable to launch the Koru window for a selected result.
    /// Store recovery must not clear this independently owned message.
    host_warning: Option<String>,
    /// Chats whose first words no window took.
    not_sent: Vec<NotSent>,
    /// What is being saved or was just said, in the list's place.
    progress: Option<Progress>,
    recent_queries: Vec<RecentQuery>,
    pinned: Vec<(String, DocumentId, WorkspaceId, bool)>,
    filters: FilterState,
    sort: SearchSort,
    menu: SearchMenu,
    menu_scroll: f32,
    /// Every live tag in scope, most-used first, for the `#tag` completion.
    /// Fetched once per scope on the background channel, never per keystroke.
    tags: Vec<TagCompletion>,
    /// Every filterable attribute in scope, in registry order, for the `/key`
    /// chooser. **Fetched in the same answer as the tags** and cached for the
    /// same reason: nothing per keystroke may touch the store.
    definitions: Vec<filters::FilterDefinition>,
    /// Whether the scope's tables have been asked for since it last changed, so
    /// a scope with genuinely no tags is not re-requested forever.
    scope_tables_requested: bool,
    /// Indices into [`tags`](Self::tags) matching the token being typed, and
    /// the byte range that token occupies in the query. Recomputed on every
    /// keystroke; `None` when the caret is not in a `#tag`.
    tag_hits: Vec<usize>,
    tag_token: Option<std::ops::Range<usize>>,
    /// What the caret is in the middle of, as far as the `/key` chooser is
    /// concerned: a key being chosen, a value being typed, or neither.
    /// Recomputed on every keystroke; `None` closes the chooser.
    filter_context: Option<filters::Context>,
    /// The rows on offer for [`filter_context`](Self::filter_context) — indices
    /// into [`definitions`](Self::definitions) while a key is being chosen, and
    /// into that definition's `options` while a value is.
    filter_hits: Vec<usize>,
    /// The calendar a temporal `/key` opens, and the before/after/24h step
    /// behind it ([ADR-220](../../../docs/decisions/ADR-201-225.md#adr-220-duefilter--due-opens-the-calendar-then-asks-which-side-and-a-bound-that-names-two-kinds-is-written-twice)).
    ///
    /// **Present only while `menu == SearchMenu::Filters`**, and derived from
    /// the caret like everything else about that popover: it is built when the
    /// caret enters a temporal value and dropped when it leaves, so a calendar
    /// cannot outlive the key it belonged to. While it is here it **owns the
    /// keyboard**, which is what makes `2w` and `+3d` typable into its phrase
    /// box rather than into the query.
    temporal: Option<due_picker::DueFilterPicker>,
    /// Keyboard/pointer highlight for the simple popovers. Kept separate from
    /// the results list so an open profile picker cannot move the result that
    /// Enter would otherwise open.
    menu_selected: Option<usize>,
    /// Which shape the surface has, and where it is.
    frame: LauncherFrame,
    hosted: mode::Hosted,
    /// The workspaces new things may go to, the likeliest first. See
    /// [`LauncherSurface::destination`].
    destinations: Vec<WorkspaceId>,
    /// What the New tiles start by default; `None` while the host offers none.
    new_defaults: Option<NewDefaults>,
    host: Option<Box<dyn LauncherHost>>,
    /// The host's places ([`Place`]).
    places: Vec<Place>,
    /// The places, commands and settings the typed words name, before and
    /// after what the Store found.
    leading: Vec<Offered>,
    trailing: Vec<Offered>,
    /// What this device opened lately; `None` until the first answer.
    recents: Option<Vec<RecentItem>>,
    /// The gateway's mark for when Recent was last cleared, and for whom.
    recents_cleared: Option<(ProfileId, i64)>,
    /// The words in the field are the last search offered again, and nobody
    /// has touched them.
    remembered: bool,
    /// The last thing searched for, and the one before this text was typed:
    /// what is made from the text is not a search.
    last_query: String,
    settled_query: String,
    /// The wall clock due dates are read against.
    clock: fn() -> chrono::NaiveDateTime,
    /// What the person asked for that is no result, until the host takes it.
    action: Option<LauncherAction>,
    /// What was pasted and is no word to search for.
    pasted: Option<std::sync::Arc<Pasted>>,
    reading_clipboard: Option<Reading>,
    paste_failed: bool,
    /// The host's words in the empty box, over the surface's own.
    placeholder: Option<String>,
    tooltip: Tooltip,
    exiting: ExitList<String>,
    exiting_hits: Vec<(usize, SearchHit)>,
    scroll_drag: Option<f32>,
    request_seq: u64,
    pending_read: Option<u64>,
    pending_replace: Option<u64>,
    /// Since when the rows on screen have been an older answer's.
    replacing_since: Option<Instant>,
    /// What the page on screen answers, which is what its words are about
    /// until the next answer. `None` while it answers another kind of question.
    answered: Option<Answered>,
    /// The footer says *Searching…*.
    said_searching: bool,
    /// The lifecycle catalog is read on the background channel. While it is
    /// pending the standalone agent window still needs a maintenance wake,
    /// even though no search page can safely be requested yet.
    pending_catalog: bool,
    selection_restore: Option<state::SearchSessionSelection>,
    reader: Option<SearchReader>,
    /// The one line about pictures and scans: the reader's state as last
    /// fetched, and where the keyboard and pointer are on it (OCR Plan 2.5).
    offer: offer::Offer,
    target: Option<Target>,
    window_request: Option<WindowRequest>,
}

/// The question a page answers.
struct Answered {
    words: String,
    /// Where it looked and what it left out, without the words.
    looked: SearchQuery,
}

impl Default for LauncherSurface {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
