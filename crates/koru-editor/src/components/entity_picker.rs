// SPDX-License-Identifier: MPL-2.0

//! The `@` entity picker.
//!
//! The query remains in the document. This component owns only presentation,
//! selection and workspace scope; the container answers its search requests
//! through Koru's shared store-backed search service.

use koru_core::{DocumentId, NodeId, ProfileId, WorkspaceId};
use koru_draw::geometry::Rect;
use koru_draw::text::TextEngine;
use winit::keyboard::{Key, ModifiersState, NamedKey};

use super::Outcome;
use super::text_field::TextField;
use crate::trigger::{DocumentTarget, MentionTarget, PillSpec, Trigger};

/// Quiet scope guidance below the selectable rows.
pub const FOOTER_H: f32 = 28.0;
pub const MAX_ROWS: usize = 7;
/// The height of the own-query band a move-mode picker adds above the rows.
pub const FIELD_H: f32 = 36.0;

/// The band's rect, panel-local. Mirrors `emoji_picker::search_rect`'s shape:
/// inset by the panel padding, a little shorter than its band.
pub fn field_rect(panel_w: f32) -> Rect {
    let pad = koru_draw::theme::PANEL_PAD;
    Rect::new(pad, pad, panel_w - pad * 2.0, FIELD_H - 8.0)
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WorkspaceChoice {
    pub profile: ProfileId,
    pub profile_name: String,
    pub id: WorkspaceId,
    pub name: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DocumentChoice {
    pub target: DocumentTarget,
    pub title: String,
    pub breadcrumb: String,
    /// True when the hit is a workspace file rather than a page.
    pub is_file: bool,
    /// **The hit is a folder**, and this is the color its mark wears in the
    /// workspace tree. A folder is referenced as a page is — the same saved
    /// reference — and only drawn differently, so the host says which hits
    /// are folders; `None` is a page or a file. Only the `@` picker offers
    /// one: a move and a standalone link drop them
    /// ([`EntityPicker::set_results`]).
    pub folder: Option<koru_draw::pill::FolderTint>,
}

/// **One choice the host adds above the documents**: something the `@` can
/// name that is not a page. The picker knows nothing about what it is; it
/// shows the title, filters by it, and hands the id back in the pill it
/// commits.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExtraChoice {
    /// The host's own id for the choice. Never shown.
    pub id: String,
    /// A Bot's face in place of the section glyph, carried through filtering.
    pub face: Option<u8>,
    pub title: String,
    /// A short state the row says beside the section's label, such as
    /// *Paused*. `None` for a choice with nothing to say.
    pub note: Option<String>,
    /// **The choice is a folder of the host's own** — one kept on disk, with
    /// no document to reference — and not what the rest of its section is.
    /// `None` is an ordinary row of the section.
    pub folder: Option<ExtraFolder>,
}

/// How many of the host's own folders one query lists.
const MAX_HOST_FOLDERS: usize = 4;

/// **A folder the host offers to `@` that is not a document.** Its row leads
/// with the folder mark in the folder's own color and says where it is kept;
/// its pill is recorded under its own role with the host's id for it. It is
/// found by typing its name: an `@` with nothing after it lists none, so
/// opening the picker does not put a disk's folders above the pages.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExtraFolder {
    /// The role the pill is recorded under, in place of the section's.
    pub role: String,
    /// What the row says at its right, in the person's language.
    pub label: String,
    /// The color the folder's mark wears in the workspace tree.
    pub tint: koru_draw::pill::FolderTint,
}

/// **One host-fed section above the documents.** A host may feed several
/// ([`EntityPicker::set_extras`]): they are listed in the order given, each
/// with its own role, kind word and glyph, and the pages follow. Empty by
/// default, and an empty one is exactly the picker without it: no row, no
/// height, no keyboard stop.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExtraSection {
    /// What every row of the section is, in the person's language: the
    /// quiet word at the row's right, where a document says where it is.
    pub label: String,
    /// The role a committed choice's pill is recorded under.
    pub role: String,
    /// The glyph every row leads with; the document mark when there is none.
    pub icon: Option<char>,
    pub choices: Vec<ExtraChoice>,
    /// Whether the section is listed **while nothing is typed**. A section
    /// that is not appears once the typed text matches one of its choices —
    /// which is how a long list (every chat, every project) stays out of a
    /// picker somebody opened to link a page.
    pub show_when_empty: bool,
}

/// An empty section that would be listed with nothing typed: what every
/// section was before a host could feed more than one.
impl Default for ExtraSection {
    fn default() -> Self {
        Self {
            label: String::new(),
            role: String::new(),
            icon: None,
            choices: Vec::new(),
            show_when_empty: true,
        }
    }
}

/// One section is a list of one, so a host with a single section — the chat
/// composer — hands it over as it always has.
impl From<ExtraSection> for Vec<ExtraSection> {
    fn from(section: ExtraSection) -> Self {
        vec![section]
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct EntitySearchRequest {
    pub query: String,
    pub workspaces: Vec<WorkspaceId>,
}

impl EntitySearchRequest {
    /// Resolve an empty mention once for every host. Window recents win; when
    /// there are none, a document-kind filter asks the search index for the
    /// scoped document list without turning an ordinary blank search into a
    /// whole-corpus query.
    pub fn with_document_fallback(mut self, has_recents: bool) -> Option<Self> {
        if self.query.trim().is_empty() {
            if has_recents {
                return None;
            }
            self.query = "doc:".into();
        }
        Some(self)
    }
}

/// Which list the picker is showing.
///
/// An enum rather than a set of booleans because the row arithmetic — how
/// many rows there are, which one a click landed on, what scrolls, what a
/// selection commits — branches on it in eight places. Two independent flags
/// would make four states of which half are meaningless.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Stage {
    /// Matching documents, plus the pinned "new page" row.
    Documents,
    /// Headings of one document, entered by typing `#`.
    Headings(Headings),
    BotThreads(BotThreads),
}

/// The host supplies this role only on assignment-capable surfaces. Chat's
/// ordinary Bot mentions continue to commit a mention, with no drill-down.
pub const ASSIGN_BOT: &str = "assign-bot";

/// Picker-only shortcut. A Room supplies it alongside its eligible members.
/// The editor commits ordinary mentions, never this id.
pub const ROOM_EVERYONE: &str = "room:everyone";

/// **The role of the *New chat* row**: an action, like [`ASSIGN_BOT`], not a
/// thing a pill can name. Choosing it erases the typed `@…` and asks the
/// host for a new chat about the row (`ViewState::wants_chat`); nothing is
/// committed to the document.
///
/// The row steps aside: with nothing typed the highlight starts below it,
/// where it started before the row existed, so `@` then Enter still means
/// the first Bot or the first page. Typed text that matches it puts it
/// first, highlighted.
pub const NEW_CHAT: &str = "new-chat";

/// The name the *New chat* row answers to in every language, as a slash
/// command answers to its English name everywhere: typed text that is a
/// prefix of it lists the row.
const NEW_CHAT_NAME: &str = "chat";

/// **One Bot's conversations**, entered by `#` on a highlighted Bot.
///
/// Its first row is ***Link to {Bot}***: the Bot itself, linked without
/// starting any work (ADR-000-objectlinks). That row is there the moment the
/// stage opens — while the conversations load, when loading fails, and when
/// the Bot has none — because linking the Bot needs nothing from that read.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BotThreads {
    pub anchor: ExtraChoice,
    anchor_row: usize,
    all: Vec<ExtraChoice>,
    /// The rows listed: the *Link to {Bot}* row when
    /// [`links_bot`](Self::links_bot) says so, then the conversations that
    /// match what is typed after the `#`.
    pub shown: Vec<ExtraChoice>,
    /// Whether row 0 of [`shown`](Self::shown) is the *Link to {Bot}* row.
    link_shown: bool,
    pub loading: bool,
    pub error: Option<String>,
    requested: bool,
}

impl BotThreads {
    fn new(anchor: ExtraChoice, anchor_row: usize, filter: &str) -> Self {
        let mut threads = Self {
            anchor,
            anchor_row,
            all: Vec::new(),
            shown: Vec::new(),
            link_shown: false,
            requested: false,
            loading: true,
            error: None,
        };
        threads.filter(filter);
        threads
    }

    /// The *Link to {Bot}* row: the Bot's own id under the words that say
    /// what choosing it does.
    fn link_row(&self) -> ExtraChoice {
        ExtraChoice {
            id: self.anchor.id.clone(),
            face: self.anchor.face,
            title: koru_i18n::fill(
                koru_i18n::t(koru_i18n::current(), koru_i18n::Key::ObjectLinkToBot),
                &[self.anchor.title.as_str()],
            ),
            note: None,
            folder: None,
        }
    }

    /// Typed text filters the link row like any other: it answers to the
    /// Bot's name and to its own words.
    fn filter(&mut self, query: &str) {
        let needle = query.trim().to_lowercase();
        let link = self.link_row();
        self.link_shown = needle.is_empty()
            || link.title.to_lowercase().contains(&needle)
            || self.anchor.title.to_lowercase().contains(&needle);
        self.shown = self
            .link_shown
            .then_some(link)
            .into_iter()
            .chain(
                self.all
                    .iter()
                    .filter(|c| c.title.to_lowercase().contains(&needle))
                    .cloned(),
            )
            .collect();
    }

    /// Whether `row` of [`shown`](Self::shown) links the Bot itself.
    pub fn links_bot(&self, row: usize) -> bool {
        self.link_shown && row == 0
    }

    /// How many of the listed rows are conversations.
    fn conversations(&self) -> usize {
        self.shown.len() - usize::from(self.link_shown)
    }

    /// **Whether a line under the rows says where the conversations stand**
    /// — still loading, the read failed, or there are none. It takes a row
    /// of the panel and is never a choice.
    pub fn status_row(&self) -> bool {
        self.conversations() == 0
    }

    /// The rows the panel lays out: the listed ones and the status line.
    fn rows(&self) -> usize {
        self.shown.len() + usize::from(self.status_row())
    }
}

/// The heading stage's own state.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Headings {
    /// The document whose headings these are, snapshotted when `#` was typed.
    ///
    /// **Snapshotted, never re-read.** A document search answer can still be in
    /// flight when the stage opens, and letting a late answer re-point `sel`
    /// would move the link somewhere the person never chose.
    pub anchor: DocumentChoice,
    /// Where the anchor sat in `hits`, so backspacing over the `#` puts the
    /// highlight back on the row it came from.
    pub anchor_row: usize,
    /// Every heading the document has, in reading order.
    pub all: Vec<HeadingChoice>,
    /// Those matching the text after the `#`.
    pub shown: Vec<HeadingChoice>,
    /// Whether the outline has arrived.
    pub loading: bool,
    /// Whether the read model has this document at all. An empty `all` with
    /// this false means "still indexing", which is a different sentence.
    pub projected: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HeadingChoice {
    pub node: NodeId,
    pub level: u8,
    pub text: String,
}

pub struct EntityPicker {
    pub trigger: Trigger,
    pub query: String,
    pub hits: Vec<DocumentChoice>,
    /// The host-fed sections, whole, as the host last gave them and in its
    /// order ([`set_extras`](Self::set_extras)), less any with no choices.
    /// Only the mention picker takes them: a move and a standalone link
    /// choose documents and nothing else.
    pub extras: Vec<ExtraSection>,
    /// The sections' choices that match what is typed, in the order they
    /// are listed — section by section, **above the documents**, and the
    /// first rows the keyboard reaches.
    pub extra_shown: Vec<ExtraChoice>,
    /// For each row of [`extra_shown`](Self::extra_shown), which of
    /// [`extras`](Self::extras) it belongs to
    /// ([`section_of`](Self::section_of)).
    extra_section: Vec<usize>,
    pub workspaces: Vec<WorkspaceChoice>,
    pub selected_workspaces: Vec<WorkspaceId>,
    pub current_workspace: Option<WorkspaceId>,
    /// Ctrl+Space widens the current-workspace search for this picker only.
    pub widened_scope: bool,
    pub sel: usize,
    pub first: usize,
    pub stage: Stage,
    /// The part of `query` before the first `#` — what the document search is
    /// asked for. Frozen while the heading stage is open, so typing a heading
    /// filter never re-runs the document search.
    pub document_query: String,
    /// The current document, offered as the anchor for a bare `@#`. A page
    /// links to a heading of its own more often than to anything else.
    pub current_document: Option<DocumentChoice>,
    /// An outline is owed for this document.
    pub(super) headings_dirty: Option<DocumentId>,
    /// **The person moved the highlight with the arrow keys** since the list
    /// was last laid out for what is typed. What tells `@`, arrow to a Bot,
    /// `#` (that Bot's conversations) from a bare `@#` (this page's own
    /// headings), which rests on the first Bot without anyone having chosen
    /// it.
    moved: bool,
    pub loading: bool,
    pub unavailable: bool,
    /// Optional host explanation shown instead of "No matches" when results
    /// were filtered out (e.g., pages already attached to a Bot).
    pub empty_note: Option<String>,
    pub(super) dirty: bool,
    pub(super) scrollbar_drag: Option<f32>,
    /// This picker chooses where a selection **moves**, not what a pill
    /// mentions: a commit is routed to the move machinery instead of
    /// `commit_pill`, and the query lives in [`own_query`](Self::own_query).
    pub move_mode: bool,
    /// The panel's own query field. `Some` only in move mode — the mention
    /// picker's query is the `@…` text in the document, but a move opens over
    /// a selection, so there is no place in the document to type into.
    pub own_query: Option<TextField>,
    /// What the own-query field says while it is empty — the panel's own
    /// words for what typing here does (*Move to…*, *Add a document or
    /// file…*).
    pub own_hint: &'static str,
    /// This picker **links an existing document or file from outside any
    /// document** — a Tasks page's *Add existing…*. It has its own query
    /// field (there is no body to type `@…` into) and no *Add new document*
    /// row (nothing is being written), `#` is ordinary text (a page links
    /// to a document, not into one), and the scope is the page's profile.
    pub link_mode: bool,
    /// The commit that just happened was Ctrl+Enter or Shift+Enter: perform
    /// the move but stay here — no tab for the new page, no navigation. Read
    /// by the move routing; meaningless for the mention picker.
    pub stay_on_commit: bool,
    /// The commit was Shift+Enter: the created document becomes a **child**
    /// of the one the selection left, not its sibling.
    pub child_on_commit: bool,
}

/// Manual because a [`TextField`] is not `Clone` — it owns a parley layout.
/// The one cloner is `Overlay::refresh`, which only ever runs for the
/// document-driven mention picker; a move-mode picker (`Anchor::Insert` or
/// `Anchor::Selection`) never reaches it, so dropping the field here loses
/// nothing that can exist on the path that clones.
impl Clone for EntityPicker {
    fn clone(&self) -> Self {
        debug_assert!(
            self.own_query.is_none(),
            "a move-mode picker is never document-driven, so nothing should clone it"
        );
        Self {
            trigger: self.trigger.clone(),
            query: self.query.clone(),
            hits: self.hits.clone(),
            extras: self.extras.clone(),
            extra_shown: self.extra_shown.clone(),
            extra_section: self.extra_section.clone(),
            workspaces: self.workspaces.clone(),
            selected_workspaces: self.selected_workspaces.clone(),
            current_workspace: self.current_workspace,
            widened_scope: self.widened_scope,
            sel: self.sel,
            first: self.first,
            stage: self.stage.clone(),
            document_query: self.document_query.clone(),
            current_document: self.current_document.clone(),
            headings_dirty: self.headings_dirty,
            moved: self.moved,
            loading: self.loading,
            unavailable: self.unavailable,
            empty_note: self.empty_note.clone(),
            dirty: self.dirty,
            scrollbar_drag: self.scrollbar_drag,
            move_mode: self.move_mode,
            own_query: None,
            own_hint: self.own_hint,
            link_mode: self.link_mode,
            stay_on_commit: self.stay_on_commit,
            child_on_commit: self.child_on_commit,
        }
    }
}

impl EntityPicker {
    pub fn new(trigger: Trigger) -> Self {
        Self {
            trigger,
            query: String::new(),
            hits: Vec::new(),
            extras: Vec::new(),
            extra_shown: Vec::new(),
            extra_section: Vec::new(),
            workspaces: Vec::new(),
            selected_workspaces: Vec::new(),
            current_workspace: None,
            widened_scope: false,
            sel: 0,
            first: 0,
            stage: Stage::Documents,
            document_query: String::new(),
            current_document: None,
            headings_dirty: None,
            moved: false,
            loading: true,
            unavailable: false,
            empty_note: None,
            dirty: true,
            scrollbar_drag: None,
            move_mode: false,
            own_query: None,
            own_hint: "",
            link_mode: false,
            stay_on_commit: false,
            child_on_commit: false,
        }
    }

    /// The picker as a Tasks page's *Add existing document or file*: the
    /// `@` list — documents and files together, `file:` and `doc:` narrowing
    /// it — with its own query field focused from the first keystroke.
    pub fn for_link(engine: &mut TextEngine) -> Self {
        // The picker is not anchored in any document, and nothing here
        // reads the trigger: a placeholder `@` with a throwaway node.
        let trigger = Trigger {
            kind: crate::trigger::TriggerKind::At,
            start: 0,
            node: NodeId::new(),
            anchor: crate::trigger::Anchor::TriggerText,
            stable: None,
        };
        let mut picker = Self::new(trigger);
        picker.link_mode = true;
        // In the process's language: the field keeps its `&'static str`,
        // so every host reads it as before (English: *Add a document or
        // file…*).
        picker.own_hint = koru_i18n::t(koru_i18n::current(), koru_i18n::Key::EntityLinkHint);
        picker.own_query = Some(TextField::new(engine, koru_draw::theme::role::ui()));
        picker
    }

    /// **How many host-fed rows stand above the documents now.** None
    /// outside the document list: the heading stage lists one document's
    /// headings and nothing else.
    pub fn lead(&self) -> usize {
        match self.stage {
            Stage::Documents => self.extra_shown.len(),
            Stage::Headings(_) | Stage::BotThreads(_) => 0,
        }
    }

    /// The section a listed host row belongs to: its role, kind word and
    /// glyph. `None` for a row that is a document, and outside the document
    /// list.
    pub fn section_of(&self, row: usize) -> Option<&ExtraSection> {
        if row >= self.lead() {
            return None;
        }
        self.extras.get(*self.extra_section.get(row)?)
    }

    /// **Where the highlight rests** in the document list: the top row,
    /// except that with nothing typed it starts below the *New chat* row
    /// ([`NEW_CHAT`]) — on the first Bot or the first page, where it started
    /// before that row existed.
    fn rest_row(&self) -> usize {
        if !matches!(self.stage, Stage::Documents) || !self.document_query.trim().is_empty() {
            return 0;
        }
        self.extra_section
            .iter()
            .take_while(|section| {
                self.extras
                    .get(**section)
                    .is_some_and(|section| section.role == NEW_CHAT)
            })
            .count()
    }

    /// **Take the host's sections**, one or several. Compares first, like
    /// the recents: this is called from the per-gesture sync, and answering
    /// "changed" for identical sections would spin the redraw loop. A
    /// section with no choices is no section, so feeding an empty one is
    /// feeding nothing.
    ///
    /// The highlight stays on what it was on: a document the person moved
    /// to keeps its place under however many rows now stand above it, and
    /// a choice of a section is found again by its role and id. A highlight
    /// still at rest stays at rest ([`rest_row`](Self::rest_row)).
    pub fn set_extras(&mut self, sections: impl Into<Vec<ExtraSection>>) -> bool {
        let mut sections: Vec<ExtraSection> = sections.into();
        sections.retain(|section| !section.choices.is_empty());
        if self.move_mode || self.link_mode || self.extras == sections {
            return false;
        }
        let before = self.lead();
        let rested = self.sel == self.rest_row();
        let held = self
            .extra_shown
            .get(self.sel)
            .filter(|_| self.sel < before)
            .map(|choice| choice.id.clone())
            .zip(
                self.section_of(self.sel)
                    .map(|section| section.role.clone()),
            );
        self.extras = sections;
        self.filter_extras();
        let after = self.lead();
        if matches!(self.stage, Stage::Documents) {
            let found = held.as_ref().and_then(|(id, role)| {
                (0..after).find(|row| {
                    self.extra_shown[*row].id == *id
                        && self
                            .section_of(*row)
                            .is_some_and(|section| section.role == *role)
                })
            });
            self.sel = match (found, held) {
                (Some(row), _) => row,
                // What the highlight was on is gone: back to rest.
                (None, Some(_)) => self.rest_row(),
                // At rest, untouched, stays at rest: sections that arrive as
                // the picker opens are what the person sees first.
                (None, None) if rested => self.rest_row(),
                (None, None) if self.sel >= before => self.sel - before + after,
                (None, None) => self.rest_row(),
            };
            self.sel = self.sel.min(self.total_count().saturating_sub(1));
            self.ensure_selected_visible();
        }
        true
    }

    /// The sections' choices matching the document half of the query, one
    /// section after another in the host's order. Within a section: every
    /// choice while nothing is typed (if the section shows itself then),
    /// then titles that start with the query before titles that only
    /// contain it, each group in the host's order. A query that narrows the
    /// search to one kind (`doc:`, `file:`) asks for documents, so it lists
    /// none of them.
    fn filter_extras(&mut self) {
        self.extra_shown.clear();
        self.extra_section.clear();
        let query = self.document_query.trim().to_lowercase();
        if query.starts_with("doc:") || query.starts_with("file:") {
            return;
        }
        // A few of the host's folders at most, over every section: a disk
        // can hold hundreds under one name, and the pages the person is as
        // likely after come below these.
        let mut folders = 0;
        for (index, section) in self.extras.iter().enumerate() {
            if query.is_empty() && !section.show_when_empty {
                continue;
            }
            // **The New chat row is an action, not a name to search for.**
            // It answers to the start of its label or of a word in it, and
            // to its English name typed in any language — never to a letter
            // somewhere inside it. Matched it takes the top row and with it
            // the Enter, so the loose rule the names below get would hand
            // `@a` to a new chat.
            let action = section.role == NEW_CHAT;
            let named = action && NEW_CHAT_NAME.starts_with(&query);
            let mut starts = Vec::new();
            let mut contains = Vec::new();
            for choice in &section.choices {
                // A folder is found by its name, never listed unasked,
                // whatever its section does with nothing typed.
                if choice.folder.is_some() && query.is_empty() {
                    continue;
                }
                let title = choice.title.to_lowercase();
                let everyone = choice.id == ROOM_EVERYONE;
                if everyone && matches!(query.as_str(), "all" | "everyone") {
                    starts.insert(0, choice.clone());
                } else if title.starts_with(&query)
                    || everyone && ("all".starts_with(&query) || "everyone".starts_with(&query))
                {
                    starts.push(choice.clone());
                } else if action {
                    if named
                        || title
                            .split_whitespace()
                            .any(|word| word.starts_with(&query))
                    {
                        contains.push(choice.clone());
                    }
                } else if title.contains(&query) {
                    contains.push(choice.clone());
                }
            }
            starts.extend(contains);
            starts.retain(|choice| {
                choice.folder.is_none() || {
                    folders += 1;
                    folders <= MAX_HOST_FOLDERS
                }
            });
            self.extra_section
                .extend(std::iter::repeat_n(index, starts.len()));
            self.extra_shown.extend(starts);
        }
    }

    /// The document half of the query, and the section filtered by it.
    fn set_document_query(&mut self, query: &str) {
        self.document_query = query.to_owned();
        self.filter_extras();
    }

    /// Whether the pinned *Add new document* row is on offer. Every picker
    /// but the standalone link one pins it.
    pub fn has_create_row(&self) -> bool {
        !self.link_mode
    }

    /// How many result rows the document list shows: all of them, less the
    /// pinned create row where there is one.
    pub fn doc_capacity(&self) -> usize {
        if self.has_create_row() {
            MAX_ROWS - 1
        } else {
            MAX_ROWS
        }
    }

    /// The picker in move mode, with its own query field focused from the
    /// first keystroke. Every stage is kept: the workspace scope is what makes
    /// a cross-workspace move reachable, and `#` still drills into headings —
    /// there it chooses where *under* a document the selection lands.
    ///
    /// `prefill` seeds the field — the text the selection started as, so an
    /// existing document with that title surfaces as a hit at once and "Add
    /// new page" is already titled. The caret lands at its end (what
    /// `set_text` does); typing appends, backspacing edits it away.
    pub fn for_move(engine: &mut TextEngine, trigger: Trigger, prefill: &str) -> Self {
        let mut picker = Self::new(trigger.clone());
        picker.move_mode = true;
        picker.own_hint = "Move to\u{2026}";
        let mut field = TextField::new(engine, koru_draw::theme::role::ui());
        if !prefill.is_empty() {
            field.set_text(engine, prefill);
        }
        picker.own_query = Some(field);
        if !prefill.is_empty() {
            // Through the same door typing uses, so the stage derives and the
            // search request is owed exactly as if it had been typed.
            picker.refilter(trigger, prefill);
        }
        picker
    }

    /// The extra height the own-query band adds, zero for the mention picker.
    pub fn field_band(&self) -> f32 {
        if self.own_query.is_some() {
            FIELD_H
        } else {
            0.0
        }
    }

    pub fn click_field(&mut self, engine: &mut TextEngine, x: f32, panel_w: f32) {
        let rect = field_rect(panel_w);
        if let Some(field) = &mut self.own_query {
            field.click(engine, x - rect.x + field.scroll());
        }
    }

    /// One key, own-query flavour: list navigation stays the list's, and
    /// everything else types into the field and re-filters from it.
    pub fn key_full(
        &mut self,
        engine: &mut TextEngine,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> Outcome {
        if koru_keys::registry::REGISTRY
            .iter()
            .find(|shortcut| shortcut.id == koru_keys::ShortcutId::WidenEntityScope)
            .is_some_and(|shortcut| shortcut.chord.matches(key, text, mods))
        {
            self.widen_scope();
            return Outcome::Consumed;
        }
        let named = match key {
            Key::Named(n) => Some(*n),
            _ => None,
        };
        // Space completes an exact group alias only in the active picker.
        // Quoted text, pasted prose and closed pickers never address Bots.
        if (text == Some(" ") || named == Some(NamedKey::Space))
            && mods.is_empty()
            && matches!(self.stage, Stage::Documents)
            && self
                .extra_shown
                .get(self.sel)
                .is_some_and(|c| c.id == ROOM_EVERYONE)
            && ["all", "everyone"]
                .iter()
                .any(|alias| self.query.trim().eq_ignore_ascii_case(alias))
        {
            return self.choose(self.sel);
        }
        if self.own_query.is_none()
            || matches!(
                named,
                Some(NamedKey::ArrowDown | NamedKey::ArrowUp | NamedKey::Enter | NamedKey::Tab)
            )
        {
            // Modified commits, recorded here where the modifiers are still
            // in hand and read by the move routing off the outcome this
            // produces. Ctrl+Enter means commit *without following*;
            // Shift+Enter additionally makes the created document a **child**
            // of the one the selection left, and stays too — a sub-page you
            // meant to keep working past.
            if matches!(named, Some(NamedKey::Enter | NamedKey::Tab)) {
                self.child_on_commit = mods.shift_key();
                self.stay_on_commit = mods.control_key() || mods.super_key() || mods.shift_key();
            }
            return self.key(named);
        }
        let Some(field) = &mut self.own_query else {
            return self.key(named);
        };
        field.key(engine, key, text, mods);
        let query = field.raw_text().to_owned();
        let trigger = self.trigger.clone();
        self.refilter(trigger, &query);
        Outcome::Consumed
    }

    pub fn row_count(&self) -> usize {
        self.total_count().max(1).min(MAX_ROWS)
    }

    fn total_count(&self) -> usize {
        match &self.stage {
            // Always at least one row: with no headings it is the row that
            // says so, and choosing it commits the document-level pill. That
            // is what keeps the empty case out of the key handling entirely.
            Stage::Headings(headings) => headings.shown.len().max(1),
            Stage::BotThreads(threads) => threads.rows(),
            // A create row remains available even with no matches.
            Stage::Documents => self.lead() + self.hits.len() + usize::from(self.has_create_row()),
        }
    }

    /// The headings on offer, if that is the visible list.
    pub fn headings(&self) -> Option<&Headings> {
        match &self.stage {
            Stage::Headings(headings) => Some(headings),
            _ => None,
        }
    }

    pub fn height(&self) -> f32 {
        koru_draw::theme::PANEL_PAD * 2.0
            + self.field_band()
            + FOOTER_H
            + self.row_count() as f32 * koru_draw::theme::ROW_H
    }

    pub fn set_context(
        &mut self,
        current: WorkspaceId,
        mut workspaces: Vec<WorkspaceChoice>,
    ) -> bool {
        // A page may link to another workspace in its profile. Keep the
        // profile boundary while allowing its documents and files together.
        if self.link_mode
            && let Some(profile) = workspaces
                .iter()
                .find(|workspace| workspace.id == current)
                .map(|workspace| workspace.profile)
        {
            workspaces.retain(|workspace| workspace.profile == profile);
        }
        // A move never crosses a profile — the shell refuses it at commit, so
        // offering another profile's documents is offering a dialog. The
        // mention picker keeps the whole catalog: an inline mention may point
        // to a document in another profile.
        if self.move_mode
            && let Some(profile) = workspaces
                .iter()
                .find(|workspace| workspace.id == current)
                .map(|workspace| workspace.profile)
        {
            workspaces.retain(|workspace| workspace.profile == profile);
        }
        let mut changed = self.current_workspace != Some(current) || self.workspaces != workspaces;
        let selected_before = self.selected_workspaces.clone();
        self.current_workspace = Some(current);
        self.workspaces = workspaces;
        if (self.widened_scope || self.link_mode) && !self.workspaces.is_empty() {
            self.selected_workspaces = self
                .workspaces
                .iter()
                .map(|workspace| workspace.id)
                .collect();
        } else {
            self.selected_workspaces = vec![current];
        }
        if self.selected_workspaces != selected_before {
            self.loading = true;
            self.dirty = true;
            changed = true;
        }
        changed
    }

    pub fn widen_scope(&mut self) -> bool {
        if self.widened_scope || !matches!(self.stage, Stage::Documents) {
            return false;
        }
        self.widened_scope = true;
        if let Some(current) = self.current_workspace {
            let workspaces = self.workspaces.clone();
            self.set_context(current, workspaces);
        }
        true
    }

    /// Take the query as it now reads in the document, and follow it.
    ///
    /// **The stage is derived here and nowhere else.** The query is not a
    /// buffer — it is recomputed from the row's text every frame — so a stage
    /// set by a `#` *keystroke* would outlive the `#` itself: backspace over it
    /// and the picker would still be listing headings for a query that no
    /// longer asks for any.
    pub fn refilter(&mut self, trigger: Trigger, query: &str) {
        self.trigger = trigger;
        if self.query == query {
            return;
        }
        self.query.clear();
        self.query.push_str(query);
        // A link goes to a document, not into one: `#` is a character.
        if self.link_mode {
            self.leave_headings(query);
            return;
        }
        match query.split_once('#') {
            // `split_once`, so a heading whose own text contains a `#` is still
            // reachable: everything after the first one is the filter.
            Some((documents, headings)) => self.enter_headings(documents, headings),
            None => self.leave_headings(query),
        }
    }

    /// Switch to — or filter within — the headings of the highlighted document.
    fn enter_headings(&mut self, documents: &str, filter: &str) {
        if let Stage::BotThreads(threads) = &mut self.stage
            && self.document_query == documents
        {
            threads.filter(filter);
            self.first = 0;
            self.sel = 0;
            return;
        }
        // **A highlighted Bot**: its conversations. With nothing typed the
        // highlight rests on the first Bot without anyone having put it
        // there, and a bare `@#` keeps meaning this page's own headings; so
        // with nothing typed the Bot has to have been arrowed to.
        if matches!(self.stage, Stage::Documents)
            && (!documents.is_empty() || self.moved)
            && self
                .section_of(self.sel)
                .is_some_and(|section| section.role == ASSIGN_BOT)
            && self.document_query == documents
            // A folder in the section is no Bot: it has no threads to list.
            && let Some(anchor) = self
                .extra_shown
                .get(self.sel)
                .filter(|choice| choice.folder.is_none())
                .cloned()
        {
            self.stage = Stage::BotThreads(BotThreads::new(anchor, self.sel, filter));
            self.headings_dirty = None;
            self.sel = 0;
            self.first = 0;
            return;
        }
        if let Stage::Headings(headings) = &mut self.stage
            && self.document_query == documents
        {
            // Still the same document: this is a keystroke in the filter, and
            // the outline is already in hand. No request, no round trip.
            headings.shown = Self::matching(&headings.all, filter);
            self.sel = 0;
            self.first = 0;
            return;
        }
        // A bare `@#` means this page's own headings; otherwise it is whatever
        // row is highlighted. The pinned "new page" row is not a document, so
        // there is nothing to look inside and the `#` stays ordinary text.
        // A row of the host's section is not a document either.
        let anchor = if documents.is_empty() {
            self.current_document.clone()
        } else {
            self.sel
                .checked_sub(self.lead())
                .and_then(|row| self.hits.get(row))
                .cloned()
        };
        let Some(anchor) = anchor else {
            self.stage = Stage::Documents;
            self.set_document_query(documents);
            self.sel = self.rest_row().min(self.total_count().saturating_sub(1));
            self.moved = false;
            self.first = 0;
            self.loading = true;
            self.dirty = true;
            return;
        };
        self.headings_dirty = Some(anchor.target.document);
        self.set_document_query(documents);
        self.stage = Stage::Headings(Headings {
            anchor,
            anchor_row: self.sel,
            all: Vec::new(),
            shown: Vec::new(),
            loading: true,
            projected: false,
        });
        self.sel = 0;
        self.first = 0;
    }

    /// Back to the document list — the `#` is gone.
    fn leave_headings(&mut self, query: &str) {
        let was = std::mem::replace(&mut self.stage, Stage::Documents);
        self.set_document_query(query);
        if let Stage::BotThreads(ref threads) = was {
            self.sel = self
                .extra_shown
                .iter()
                .position(|c| c.id == threads.anchor.id)
                .unwrap_or_else(|| threads.anchor_row.min(self.total_count().saturating_sub(1)));
            self.first = 0;
            self.ensure_selected_visible();
            return;
        }
        if let Stage::Headings(headings) = was {
            // Put the highlight back where the person left it, by identity
            // rather than by index: the hits may have been replaced while the
            // heading list was up.
            let lead = self.lead();
            self.sel = self
                .hits
                .iter()
                .position(|hit| hit.target.document == headings.anchor.target.document)
                .map(|row| lead + row)
                .unwrap_or_else(|| headings.anchor_row.min(lead + self.hits.len()));
            self.first = 0;
            self.ensure_selected_visible();
            return;
        }
        self.stage = Stage::Documents;
        self.sel = self.rest_row().min(self.total_count().saturating_sub(1));
        self.moved = false;
        self.first = 0;
        self.loading = true;
        self.dirty = true;
    }

    fn matching(all: &[HeadingChoice], filter: &str) -> Vec<HeadingChoice> {
        let filter = filter.trim().to_lowercase();
        if filter.is_empty() {
            return all.to_vec();
        }
        all.iter()
            .filter(|heading| heading.text.to_lowercase().contains(&filter))
            .cloned()
            .collect()
    }

    /// The document whose outline is owed, if any.
    pub fn take_heading_request(&mut self) -> Option<DocumentId> {
        self.headings_dirty.take()
    }

    pub fn take_bot_thread_request(&mut self) -> Option<String> {
        let Stage::BotThreads(threads) = &mut self.stage else {
            return None;
        };
        if std::mem::replace(&mut threads.requested, true) {
            return None;
        }
        Some(threads.anchor.id.clone())
    }

    pub fn set_bot_threads(&mut self, bot: &str, result: Result<Vec<ExtraChoice>, String>) -> bool {
        let Stage::BotThreads(threads) = &mut self.stage else {
            return false;
        };
        if threads.anchor.id != bot || !threads.loading {
            return false;
        }
        threads.loading = false;
        match result {
            Ok(rows) => threads.all = rows,
            Err(error) => threads.error = Some(error),
        }
        threads.filter(
            self.query
                .split_once('#')
                .map(|(_, q)| q)
                .unwrap_or_default(),
        );
        self.sel = 0;
        self.first = 0;
        true
    }

    /// File an outline. Ignored unless it is the one the stage is waiting for:
    /// an answer for a document the person has moved off must not appear.
    pub fn set_headings(
        &mut self,
        document: DocumentId,
        headings: Vec<HeadingChoice>,
        projected: bool,
    ) -> bool {
        let filter = self
            .query
            .split_once('#')
            .map(|(_, tail)| tail.to_owned())
            .unwrap_or_default();
        let Stage::Headings(stage) = &mut self.stage else {
            return false;
        };
        if stage.anchor.target.document != document {
            return false;
        }
        stage.shown = Self::matching(&headings, &filter);
        stage.all = headings;
        stage.loading = false;
        stage.projected = projected;
        self.sel = 0;
        self.first = 0;
        true
    }

    pub fn take_request(&mut self) -> Option<EntitySearchRequest> {
        if !std::mem::take(&mut self.dirty) || self.selected_workspaces.is_empty() {
            return None;
        }
        Some(EntitySearchRequest {
            // The document half, never the whole query: once a `#` is typed,
            // searching for "Design#Roll" would answer nothing and clear the
            // hits the anchor was taken from.
            query: self.document_query.clone(),
            workspaces: self.selected_workspaces.clone(),
        })
    }

    /// File the container-fed recents for an empty query in any picker mode.
    ///
    /// **Compares first.** This is called from the per-gesture sync, and a
    /// feed that answered "changed" for an identical list would invalidate,
    /// redraw, sync, and feed again — a redraw loop pinned at full speed,
    /// which is what "@ blocks the UI" turned out to be.
    pub fn set_recent_results(&mut self, hits: Vec<DocumentChoice>) -> bool {
        if !self.document_query.trim().is_empty() {
            return false;
        }
        if self.hits == hits && !self.loading {
            return false;
        }
        self.set_results(hits, false);
        true
    }

    pub fn set_results(&mut self, mut hits: Vec<DocumentChoice>, unavailable: bool) {
        // A folder is something to mention, never a page to move a selection
        // into or to attach from outside a document.
        if self.move_mode || self.link_mode {
            hits.retain(|hit| hit.folder.is_none());
        }
        self.hits = hits;
        self.unavailable = unavailable;
        self.loading = false;
        self.sel = self.sel.min(self.total_count().saturating_sub(1));
        self.ensure_selected_visible();
    }

    pub fn set_empty_note(&mut self, note: Option<String>) -> bool {
        if self.empty_note == note {
            return false;
        }
        self.empty_note = note;
        true
    }

    pub fn key(&mut self, named: Option<NamedKey>) -> Outcome {
        // The line that says where a Bot's conversations stand takes a row
        // of the panel and is never a stop.
        let len = match &self.stage {
            Stage::BotThreads(threads) => threads.shown.len().max(1),
            _ => self.total_count(),
        };
        match named {
            Some(NamedKey::ArrowDown) if len > 0 => {
                self.sel = (self.sel + 1) % len;
                self.moved = true;
                self.ensure_selected_visible();
                Outcome::Consumed
            }
            Some(NamedKey::ArrowUp) if len > 0 => {
                self.sel = (self.sel + len - 1) % len;
                self.moved = true;
                self.ensure_selected_visible();
                Outcome::Consumed
            }
            Some(NamedKey::Enter) | Some(NamedKey::Tab) => self.choose(self.sel),
            _ => Outcome::Ignored,
        }
    }

    pub fn click(&mut self, _local_x: f32, local_y: f32, _panel_w: f32) -> Outcome {
        // The own-query band sits above everything; clicks in it are routed to
        // `click_field` by the overlay before this is asked, so the geometry
        // below only has to look past it.
        let local_y = local_y - self.field_band();
        let pad = koru_draw::theme::PANEL_PAD;
        let row = ((local_y - pad) / koru_draw::theme::ROW_H).floor();
        if row < 0.0 {
            return Outcome::Consumed;
        }
        let Some(item) = self.visible_item(row as usize) else {
            return Outcome::Consumed;
        };
        self.choose(item)
    }

    fn choose(&mut self, i: usize) -> Outcome {
        if let Stage::BotThreads(threads) = &self.stage {
            let Some(row) = threads.shown.get(i) else {
                return Outcome::Consumed;
            };
            // The Bot itself, captioned by its name: a link, and no work.
            if threads.links_bot(i) {
                return Outcome::Commit(PillSpec::mention(
                    threads.anchor.title.clone(),
                    MentionTarget {
                        role: koru_core::attributes::ROLE_BOT.into(),
                        id: threads.anchor.id.clone(),
                    },
                ));
            }
            let mut label = format!("{}#{}", threads.anchor.title, row.title);
            label.truncate(label.floor_char_boundary(96));
            return Outcome::Commit(PillSpec::mention(
                label,
                MentionTarget {
                    role: koru_core::attributes::ROLE_BOT_ASSIGNMENT.into(),
                    id: row.id.clone(),
                },
            ));
        }
        if let Stage::Headings(headings) = &self.stage {
            let Some(heading) = headings.shown.get(i) else {
                // The "no headings" row. An ordinary document pill is the
                // honest outcome of asking a document with none: nothing is
                // lost by having tried.
                return Outcome::Commit(PillSpec::document(
                    headings.anchor.title.clone(),
                    headings.anchor.target,
                ));
            };
            return Outcome::Commit(PillSpec::document(
                format!("{}#{}", headings.anchor.title, heading.text),
                DocumentTarget {
                    document: headings.anchor.target.document,
                    node: Some(heading.node),
                },
            ));
        }
        let lead = self.lead();
        if i < lead {
            let (Some(choice), Some(section)) = (self.extra_shown.get(i), self.section_of(i))
            else {
                return Outcome::Consumed;
            };
            if let Some(folder) = &choice.folder {
                return Outcome::Commit(PillSpec::host_folder(
                    choice.title.clone(),
                    MentionTarget {
                        role: folder.role.clone(),
                        id: choice.id.clone(),
                    },
                    folder.tint,
                ));
            }
            return Outcome::Commit(PillSpec::mention(
                choice.title.clone(),
                MentionTarget {
                    role: section.role.clone(),
                    id: choice.id.clone(),
                },
            ));
        }
        let i = i - lead;
        if let Some(hit) = self.hits.get(i) {
            return Outcome::Commit(if hit.is_file {
                PillSpec::file(hit.title.clone(), hit.target)
            } else if let Some(tint) = hit.folder {
                PillSpec::folder(hit.title.clone(), hit.target, tint)
            } else {
                PillSpec::document(hit.title.clone(), hit.target)
            });
        }
        if i == self.hits.len() && self.has_create_row() {
            return Outcome::NewPage(self.query.trim().to_owned());
        }
        Outcome::Consumed
    }

    pub fn scope_label(&self) -> String {
        if let Stage::BotThreads(threads) = &self.stage {
            return threads.anchor.title.clone();
        }
        let single_workspace = self.selected_workspaces.len() == 1 && self.workspaces.len() <= 1;
        if (self.widened_scope || self.link_mode) && !single_workspace {
            koru_i18n::t(koru_i18n::current(), koru_i18n::Key::EntityScopeAll).into()
        } else {
            self.current_workspace
                .and_then(|only| {
                    self.workspaces
                        .iter()
                        .find(|w| w.id == only)
                        .map(|w| w.name.clone())
                })
                .unwrap_or_else(|| {
                    koru_i18n::t(koru_i18n::current(), koru_i18n::Key::EntityScopeCurrent).into()
                })
        }
    }

    pub fn scroll_rows(&mut self, delta: isize) {
        self.first = (self.first as isize + delta).clamp(0, self.max_first() as isize) as usize;
    }

    fn scroll_len(&self) -> usize {
        match &self.stage {
            Stage::Headings(headings) => headings.shown.len(),
            Stage::BotThreads(threads) => threads.shown.len(),
            Stage::Documents => self.lead() + self.hits.len(),
        }
    }

    fn visible_scroll_rows(&self) -> usize {
        let capacity = match self.stage {
            // Neither list pins a row beneath it.
            Stage::Headings(_) | Stage::BotThreads(_) => MAX_ROWS,
            // Add new page is pinned below the scrolling result rows.
            Stage::Documents => self.doc_capacity(),
        };
        self.scroll_len().min(capacity)
    }

    fn max_first(&self) -> usize {
        self.scroll_len().saturating_sub(self.visible_scroll_rows())
    }

    pub fn scrolls(&self) -> bool {
        self.max_first() > 0
    }

    pub fn scrollbar_track(&self, panel_w: f32) -> Rect {
        let (x, _) = super::command_menu::scrollbar_column(panel_w);
        Rect::new(
            x + 4.0,
            koru_draw::theme::PANEL_PAD + self.field_band(),
            super::command_menu::SCROLLBAR_W,
            self.visible_scroll_rows() as f32 * koru_draw::theme::ROW_H,
        )
    }

    pub fn scrollbar_thumb(&self, panel_w: f32) -> Rect {
        let track = self.scrollbar_track(panel_w);
        let shown = self.visible_scroll_rows() as f32;
        let h = (track.h * shown / self.scroll_len().max(1) as f32).clamp(20.0, track.h);
        let travel = (track.h - h).max(0.0);
        let t = self.first as f32 / self.max_first().max(1) as f32;
        Rect::new(track.x, track.y + travel * t, track.w, h)
    }

    pub fn press_scrollbar(&mut self, panel_w: f32, local_y: f32) {
        if !self.scrolls() {
            return;
        }
        let thumb = self.scrollbar_thumb(panel_w);
        if local_y >= thumb.y && local_y <= thumb.y + thumb.h {
            self.scrollbar_drag = Some(local_y - thumb.y);
            return;
        }
        self.scrollbar_drag = Some(thumb.h * 0.5);
        self.drag_scrollbar(panel_w, local_y);
    }

    pub fn is_dragging_scrollbar(&self) -> bool {
        self.scrollbar_drag.is_some()
    }

    pub fn drag_scrollbar(&mut self, panel_w: f32, local_y: f32) {
        let Some(grab) = self.scrollbar_drag else {
            return;
        };
        let track = self.scrollbar_track(panel_w);
        let thumb = self.scrollbar_thumb(panel_w);
        let travel = (track.h - thumb.h).max(0.0);
        let top = (local_y - track.y - grab).clamp(0.0, travel);
        self.first = if travel > 0.0 {
            (top / travel * self.max_first() as f32).round() as usize
        } else {
            0
        };
    }

    pub fn stop_scrollbar_drag(&mut self) -> bool {
        self.scrollbar_drag.take().is_some()
    }

    /// Map a physical panel row to the stable selection index. The add action
    /// is pinned after the visible hits, even while the hits themselves scroll.
    pub(super) fn visible_item(&self, row: usize) -> Option<usize> {
        if let Stage::BotThreads(threads) = &self.stage {
            return (row < MAX_ROWS && self.first + row < threads.shown.len())
                .then_some(self.first + row);
        }
        if let Stage::Headings(headings) = &self.stage {
            let visible = headings
                .shown
                .len()
                .saturating_sub(self.first)
                .min(MAX_ROWS)
                // The empty state is one selectable row.
                .max(usize::from(headings.shown.is_empty()));
            return (row < visible).then_some(self.first + row);
        }
        // The host's rows and the documents scroll as one list.
        let listed = self.lead() + self.hits.len();
        let visible_hits = listed.saturating_sub(self.first).min(self.doc_capacity());
        if row < visible_hits {
            Some(self.first + row)
        } else if row == visible_hits && self.has_create_row() {
            Some(listed)
        } else {
            None
        }
    }

    /// The item under a panel-local `y`, for a host that hovers rows itself
    /// (the standalone link picker): `None` over the field, footer and past
    /// the last row.
    pub fn item_at(&self, local_y: f32) -> Option<usize> {
        let y = local_y - self.field_band();
        let pad = koru_draw::theme::PANEL_PAD;
        if y < pad {
            return None;
        }
        let row = ((y - pad) / koru_draw::theme::ROW_H).floor();
        self.visible_item(row as usize)
    }

    pub(super) fn contains_item(&self, item: usize) -> bool {
        item < self.total_count()
    }

    fn ensure_selected_visible(&mut self) {
        let visible = match self.stage {
            Stage::Headings(_) | Stage::BotThreads(_) => MAX_ROWS,
            Stage::Documents => self.doc_capacity(),
        };
        let listed = self.lead() + self.hits.len();
        if matches!(self.stage, Stage::Documents) && self.has_create_row() && self.sel == listed {
            self.first = listed.saturating_sub(visible);
            return;
        }
        if self.sel < self.first {
            self.first = self.sel;
        } else if self.sel >= self.first + visible {
            self.first = self.sel + 1 - visible;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koru_core::DocumentId;

    fn target(_workspace: WorkspaceId) -> DocumentTarget {
        let document = DocumentId::new();
        DocumentTarget {
            document,
            node: None,
        }
    }

    fn linked(title: &str, is_file: bool) -> DocumentChoice {
        DocumentChoice {
            target: target(WorkspaceId::new()),
            title: title.into(),
            breadcrumb: String::new(),
            is_file,
            folder: None,
        }
    }

    /// **`@` offers a folder and commits it as a folder pill over a document
    /// reference** — the reference a page gets, drawn with the folder's mark
    /// in its own color (the user, 2026-12-20: "@ reference folders… use the
    /// icon color to match the workspace view"). A move and a standalone
    /// link take pages and files, so they drop it.
    #[test]
    fn a_folder_is_mentioned_like_a_page_and_never_moved_into() {
        let tint = koru_draw::pill::FolderTint::of(Some("blue"));
        let folder = DocumentChoice {
            folder: Some(tint),
            ..linked("Files", false)
        };
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_results(vec![folder.clone(), linked("Brief", false)], false);
        assert_eq!(picker.hits.len(), 2, "listed with the pages");
        let Outcome::Commit(spec) = picker.choose(0) else {
            panic!("a folder commits")
        };
        assert_eq!(spec.kind, koru_draw::pill::PillKind::Folder(tint));
        assert_eq!(spec.label, "Files");
        assert_eq!(spec.document, Some(folder.target), "the page's reference");
        assert_eq!(spec.mention, None);

        let mut engine = koru_draw::text::TextEngine::new();
        let mut moving = EntityPicker::for_move(&mut engine, Trigger::at_start(), "");
        moving.set_results(vec![folder.clone(), linked("Brief", false)], false);
        assert_eq!(moving.hits.len(), 1, "nothing moves into a folder");
        let mut linking = EntityPicker::for_link(&mut engine);
        linking.set_results(vec![folder, linked("Brief", false)], false);
        assert_eq!(linking.hits.len(), 1, "a task links a page or a file");
    }

    /// **A folder of the host's own is found by typing its name**: an `@`
    /// with nothing after it lists none, a query lists a few at most, and
    /// choosing one commits a folder pill under the folder's own role, not
    /// the section's. It is no Bot, so a `#` after it lists no threads.
    #[test]
    fn a_hosts_folder_is_offered_once_its_name_is_typed() {
        let tint = koru_draw::pill::FolderTint::of(Some("blue"));
        let folder = |id: &str, title: &str| ExtraChoice {
            id: id.to_owned(),
            title: title.to_owned(),
            note: None,
            face: None,
            folder: Some(ExtraFolder {
                role: "host.folder".into(),
                label: "External folder".into(),
                tint,
            }),
        };
        let mut section = ExtraSection {
            role: ASSIGN_BOT.into(),
            ..section()
        };
        section.choices.push(folder("f-root", "Clients"));
        section
            .choices
            .extend((0..9).map(|i| folder(&format!("f-{i}"), &format!("Client {i}"))));

        let mut picker = mention_picker();
        picker.set_context(WorkspaceId::new(), Vec::new());
        assert!(picker.set_extras(section));
        assert_eq!(picker.lead(), 3, "the Bots alone, with nothing typed");
        assert!(picker.extra_shown.iter().all(|c| c.folder.is_none()));

        picker.refilter(Trigger::at_start(), "cl");
        let shown: Vec<&str> = picker.extra_shown.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(shown, ["f-root", "f-0", "f-1", "f-2"], "a few, in order");

        picker.refilter(Trigger::at_start(), "c");
        assert_eq!(picker.extra_shown[0].id, "id-cfo", "a Bot is still a Bot");
        let row = picker
            .extra_shown
            .iter()
            .position(|c| c.id == "f-root")
            .expect("the folder is listed with them");
        let Outcome::Commit(spec) = picker.choose(row) else {
            panic!("a folder commits")
        };
        assert_eq!(spec.kind, koru_draw::pill::PillKind::Folder(tint));
        assert_eq!(spec.label, "Clients");
        assert_eq!(spec.document, None, "it is no document");
        assert_eq!(
            spec.mention,
            Some(MentionTarget {
                role: "host.folder".into(),
                id: "f-root".into(),
            })
        );

        picker.refilter(Trigger::at_start(), "clients");
        assert_eq!(picker.extra_shown[picker.sel].id, "f-root");
        picker.refilter(Trigger::at_start(), "clients#");
        assert!(
            matches!(picker.stage, Stage::Documents),
            "a folder has no threads to open"
        );
        assert_eq!(picker.take_bot_thread_request(), None);
    }

    #[test]
    fn recent_documents_win_then_an_empty_query_requests_the_document_list() {
        let workspace = WorkspaceId::new();
        let request = EntitySearchRequest {
            query: String::new(),
            workspaces: vec![workspace],
        };
        assert_eq!(request.clone().with_document_fallback(true), None);
        assert_eq!(
            request.with_document_fallback(false),
            Some(EntitySearchRequest {
                query: "doc:".into(),
                workspaces: vec![workspace],
            })
        );
        let typed = EntitySearchRequest {
            query: "budget".into(),
            workspaces: vec![workspace],
        };
        assert_eq!(typed.clone().with_document_fallback(true), Some(typed));
    }

    #[test]
    fn rows_are_above_the_scope_footer_for_hit_testing() {
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_results(vec![linked("Brief", false)], false);
        let row_y = koru_draw::theme::PANEL_PAD + koru_draw::theme::ROW_H * 0.5;
        let footer_y = picker.height() - koru_draw::theme::PANEL_PAD - FOOTER_H + 2.0;
        assert_eq!(picker.item_at(row_y), Some(0));
        assert_eq!(picker.item_at(footer_y), None);
        assert!(matches!(
            picker.click(20.0, footer_y, koru_draw::theme::PANEL_W),
            Outcome::Consumed
        ));
    }

    /// **The link picker's hint is in the person's language**: English
    /// reads as it always did, Japanese reads Japanese, and no language
    /// leaves it blank.
    #[test]
    fn the_link_pickers_hint_is_in_the_persons_language() {
        let mut engine = koru_draw::text::TextEngine::new();
        let english = koru_i18n::with_current(koru_i18n::Lang::En, || {
            EntityPicker::for_link(&mut engine).own_hint
        });
        assert_eq!(english, "Add a document or file\u{2026}");
        for lang in koru_i18n::Lang::ALL {
            let hint =
                koru_i18n::with_current(lang, || EntityPicker::for_link(&mut engine).own_hint);
            assert!(!hint.trim().is_empty(), "{lang:?}");
            if lang != koru_i18n::Lang::En {
                assert_ne!(hint, english, "{lang:?} is translated");
            }
        }
    }

    /// The standalone link picker (a Tasks page's *Add existing…*): its own
    /// query field, documents and files in one list, and nothing pinned —
    /// no *Add new document* row, since nothing is being written.
    #[test]
    fn the_link_picker_lists_documents_and_files_and_pins_no_create_row() {
        let mut engine = koru_draw::text::TextEngine::new();
        let mut picker = EntityPicker::for_link(&mut engine);
        assert!(picker.own_query.is_some(), "it types in its own field");
        assert!(!picker.has_create_row());
        assert_eq!(picker.doc_capacity(), MAX_ROWS, "no row is held back");
        assert_eq!(
            picker.row_count(),
            1,
            "an empty list keeps one row for its status"
        );
        assert!(
            matches!(picker.choose(0), Outcome::Consumed),
            "nothing to choose, and no create row to fall back to"
        );

        picker.set_results(
            vec![linked("Brief", false), linked("brief.pdf", true)],
            false,
        );
        assert_eq!(picker.row_count(), 2, "just the results");
        let Outcome::Commit(doc) = picker.choose(0) else {
            panic!("a document commits")
        };
        assert_eq!(doc.kind, koru_draw::pill::PillKind::Document);
        let Outcome::Commit(file) = picker.choose(1) else {
            panic!("a file commits")
        };
        assert_eq!(
            file.kind,
            koru_draw::pill::PillKind::File,
            "files are referenceable, and say so"
        );
        assert!(
            matches!(picker.choose(2), Outcome::Consumed),
            "past the last result is nothing, not a new page"
        );
    }

    /// A link goes to a document, not into one: `#` is a character, never the
    /// heading stage — and typing re-asks the search with the whole text.
    #[test]
    fn the_link_picker_treats_a_hash_as_text_and_searches_what_is_typed() {
        let mut engine = koru_draw::text::TextEngine::new();
        let mut picker = EntityPicker::for_link(&mut engine);
        let current = WorkspaceId::new();
        picker.set_context(current, Vec::new());
        picker.refilter(Trigger::at_start(), "plan#2");
        assert_eq!(picker.stage, Stage::Documents, "no heading stage");
        assert_eq!(picker.document_query, "plan#2");
        let request = picker.take_request().expect("a search is owed");
        assert_eq!(request.query, "plan#2");
        assert_eq!(request.workspaces, vec![current]);
    }

    /// The link picker searches all workspaces in the page's profile.
    #[test]
    fn the_link_picker_searches_the_pages_profile() {
        let mut engine = koru_draw::text::TextEngine::new();
        let mut picker = EntityPicker::for_link(&mut engine);
        let current = WorkspaceId::new();
        let profile = ProfileId::new();
        let ours = WorkspaceChoice {
            profile,
            profile_name: "Work".into(),
            id: current,
            name: "Current".into(),
        };
        let other = WorkspaceChoice {
            profile,
            profile_name: "Work".into(),
            id: WorkspaceId::new(),
            name: "Elsewhere".into(),
        };
        let another_profile = WorkspaceChoice {
            profile: ProfileId::new(),
            profile_name: "Personal".into(),
            id: WorkspaceId::new(),
            name: "Elsewhere again".into(),
        };
        picker.set_context(current, vec![ours.clone(), other.clone(), another_profile]);
        assert_eq!(picker.workspaces, vec![ours, other.clone()]);
        assert_eq!(picker.selected_workspaces, vec![current, other.id]);
        assert_eq!(
            picker.scope_label(),
            koru_i18n::t(koru_i18n::current(), koru_i18n::Key::EntityScopeAll)
        );

        // When narrowed to a single workspace (like a Bot's home workspace),
        // the footer names that workspace rather than "all workspaces".
        picker.set_context(
            current,
            vec![WorkspaceChoice {
                profile,
                profile_name: "Work".into(),
                id: current,
                name: "Alpha".into(),
            }],
        );
        assert_eq!(picker.scope_label(), "Alpha");
    }

    /// With nothing typed the list is the window's recents, as the move
    /// picker's is, so the first thing on screen is something to pick.
    #[test]
    fn the_link_picker_takes_recents_while_nothing_is_typed() {
        let mut engine = koru_draw::text::TextEngine::new();
        let mut picker = EntityPicker::for_link(&mut engine);
        assert!(picker.set_recent_results(vec![linked("Recent", false)]));
        assert_eq!(picker.hits.len(), 1);
        picker.refilter(Trigger::at_start(), "bri");
        assert!(
            !picker.set_recent_results(vec![linked("Recent", false)]),
            "once typing, the search answers"
        );
    }

    /// The standalone entry point draws the whole picker — frame, query
    /// field, scope chip, a document and a file, the empty and the busy
    /// states — and answers the panel's rect for the host's hit-testing.
    #[test]
    fn the_standalone_picker_draws_and_answers_its_rect() {
        let mut engine = koru_draw::text::TextEngine::new();
        let mut picker = EntityPicker::for_link(&mut engine);
        let mut scene = vello::Scene::new();
        let rect = crate::components::draw::draw_standalone_entity_picker(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            &mut engine,
            &mut picker,
            (12.0, 20.0),
            None,
        );
        assert_eq!(
            (rect.x, rect.y, rect.w),
            (12.0, 20.0, koru_draw::theme::PANEL_W)
        );
        assert_eq!(rect.h, picker.height());
        // Searching, then answered with one of each, then nothing found.
        picker.set_results(
            vec![linked("Brief", false), linked("brief.pdf", true)],
            false,
        );
        let rect = crate::components::draw::draw_standalone_entity_picker(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            &mut engine,
            &mut picker,
            (12.0, 20.0),
            Some(1),
        );
        assert_eq!(rect.h, picker.height(), "two rows now");
        picker.set_results(Vec::new(), false);
        crate::components::draw::draw_standalone_entity_picker(
            &mut scene,
            vello::kurbo::Affine::IDENTITY,
            &mut engine,
            &mut picker,
            (12.0, 20.0),
            None,
        );
        assert_eq!(
            picker.item_at(rect.h + 40.0),
            None,
            "past the panel is nothing"
        );
    }

    #[test]
    fn inspector_nests_all_picker_paint_inside_its_panel() {
        let mut engine = koru_draw::text::TextEngine::new();
        let mut picker = EntityPicker::for_link(&mut engine);
        picker.set_results(vec![linked("Brief", false)], false);
        let mut scene = vello::Scene::new();
        let root = vello::kurbo::Affine::IDENTITY;
        let frame = koru_draw::inspect::Frame::begin(
            1,
            root,
            koru_draw::scene::rect(0.0, 0.0, 500.0, 500.0),
        );
        crate::components::draw::draw_standalone_entity_picker(
            &mut scene,
            root,
            &mut engine,
            &mut picker,
            (12.0, 20.0),
            None,
        );
        let snapshot = frame.finish();
        let component = snapshot
            .records
            .iter()
            .position(|record| record.name == "KoruEntityPicker")
            .expect("named reusable component");
        let panel = snapshot
            .records
            .iter()
            .position(|record| record.name == "FloatingPanel")
            .expect("panel chrome");
        assert_eq!(snapshot.records[panel].parent, Some(component));
        assert!(
            snapshot
                .records
                .iter()
                .any(|record| record.name == "ScopeFooter" && record.parent == Some(panel))
        );
        for (index, record) in snapshot.records.iter().enumerate() {
            if index == component || index == panel {
                continue;
            }
            let mut parent = record.parent;
            while parent != Some(panel) && parent != Some(component) {
                parent = parent.and_then(|at| snapshot.records[at].parent);
            }
            assert_eq!(parent, Some(panel), "{} escaped the panel", record.name);
        }
    }

    #[test]
    fn duplicate_titles_remain_distinct_document_choices() {
        let workspace = WorkspaceId::new();
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_results(
            vec![
                DocumentChoice {
                    target: target(workspace),
                    title: "Hello".into(),
                    breadcrumb: "Work / One / Hello".into(),
                    is_file: false,
                    folder: None,
                },
                DocumentChoice {
                    target: target(workspace),
                    title: "Hello".into(),
                    breadcrumb: "Work / Two / Hello".into(),
                    is_file: false,
                    folder: None,
                },
            ],
            false,
        );
        let Outcome::Commit(first) = picker.choose(0) else {
            panic!("first document should commit")
        };
        let Outcome::Commit(second) = picker.choose(1) else {
            panic!("second document should commit")
        };
        assert_eq!(first.label, second.label);
        assert_ne!(first.document, second.document);
    }

    /// A move never crosses a profile, so the move-mode picker's scope
    /// holds only the current
    /// profile's workspaces. The mention picker keeps the whole catalog: a
    /// link may point anywhere.
    #[test]
    fn move_mode_scopes_to_the_current_profile() {
        let current = WorkspaceId::new();
        let ours = WorkspaceChoice {
            profile: ProfileId::new(),
            profile_name: "Work".into(),
            id: current,
            name: "Current".into(),
        };
        let foreign = WorkspaceChoice {
            profile: ProfileId::new(),
            profile_name: "Personal".into(),
            id: WorkspaceId::new(),
            name: "Elsewhere".into(),
        };

        let mut engine = koru_draw::text::TextEngine::new();
        let mut picker = EntityPicker::for_move(&mut engine, Trigger::at_start(), "");
        picker.set_context(current, vec![ours.clone(), foreign.clone()]);
        assert_eq!(picker.workspaces, vec![ours.clone()]);
        assert_eq!(picker.selected_workspaces, vec![current]);

        let mut mention = EntityPicker::new(Trigger::at_start());
        mention.set_context(current, vec![ours, foreign.clone()]);
        assert!(
            mention.workspaces.iter().any(|w| w.id == foreign.id),
            "the mention picker still offers every profile"
        );
    }

    #[test]
    fn current_scope_widens_without_changing_query() {
        let current = WorkspaceId::new();
        let other = WorkspaceId::new();
        let profile = ProfileId::new();
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_context(
            current,
            vec![
                WorkspaceChoice {
                    profile,
                    profile_name: "Profile".into(),
                    id: current,
                    name: "Current".into(),
                },
                WorkspaceChoice {
                    profile,
                    profile_name: "Profile".into(),
                    id: other,
                    name: "Other".into(),
                },
            ],
        );
        assert_eq!(picker.take_request().unwrap().workspaces, [current]);
        picker.refilter(Trigger::at_start(), "plan");
        picker.take_request();
        assert!(picker.widen_scope());
        assert_eq!(picker.query, "plan");
        assert_eq!(picker.take_request().unwrap().workspaces, [current, other]);
        assert!(!picker.widen_scope());
    }

    #[test]
    fn ctrl_space_widens_only_an_open_picker() {
        let current = WorkspaceId::new();
        let other = WorkspaceId::new();
        let profile = ProfileId::new();
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_context(
            current,
            vec![
                WorkspaceChoice {
                    profile,
                    profile_name: String::new(),
                    id: current,
                    name: "Current".into(),
                },
                WorkspaceChoice {
                    profile,
                    profile_name: String::new(),
                    id: other,
                    name: "Other".into(),
                },
            ],
        );
        let mut engine = TextEngine::new();
        assert!(matches!(
            picker.key_full(
                &mut engine,
                &Key::Named(NamedKey::Space),
                None,
                ModifiersState::CONTROL,
            ),
            Outcome::Consumed
        ));
        assert_eq!(picker.take_request().unwrap().workspaces, [current, other]);
    }

    #[test]
    fn catalog_arrival_keeps_current_workspace_scope() {
        let current = WorkspaceId::new();
        let other = WorkspaceId::new();
        let profile = ProfileId::new();
        let mut picker = EntityPicker::new(Trigger::at_start());

        picker.set_context(current, Vec::new());
        assert_eq!(picker.take_request().unwrap().workspaces, [current]);

        picker.set_context(
            current,
            vec![
                WorkspaceChoice {
                    profile,
                    profile_name: "Profile".into(),
                    id: current,
                    name: "Current".into(),
                },
                WorkspaceChoice {
                    profile,
                    profile_name: "Profile".into(),
                    id: other,
                    name: "Other".into(),
                },
            ],
        );
        assert_eq!(picker.selected_workspaces, [current]);
        assert!(picker.take_request().is_none());
    }

    #[test]
    fn no_matches_still_offers_a_new_page() {
        let mut picker = EntityPicker::new(Trigger::at_start());
        assert!(matches!(picker.choose(0), Outcome::NewPage(title) if title.is_empty()));
    }

    #[test]
    fn task_choice_commits_the_containing_document_and_node() {
        let document = DocumentId::new();
        let node = NodeId::new();
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_results(
            vec![DocumentChoice {
                target: DocumentTarget {
                    document,
                    node: Some(node),
                },
                title: "Ship café".into(),
                breadcrumb: "Work / Plan".into(),
                is_file: false,
                folder: None,
            }],
            false,
        );
        let Outcome::Commit(pill) = picker.choose(0) else {
            panic!("task choice commits");
        };
        assert_eq!(
            pill.document,
            Some(DocumentTarget {
                document,
                node: Some(node)
            })
        );
        assert_eq!(pill.label, "Ship café");
    }

    #[test]
    fn new_page_uses_the_typed_query_as_its_title() {
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.query = "someone".into();
        assert!(matches!(picker.choose(0), Outcome::NewPage(title) if title == "someone"));
    }

    #[test]
    fn pinned_new_page_row_maps_to_the_action_while_results_scroll() {
        let workspace = WorkspaceId::new();
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_results(
            (0..10)
                .map(|i| DocumentChoice {
                    target: target(workspace),
                    title: format!("Document {i}"),
                    breadcrumb: String::new(),
                    is_file: false,
                    folder: None,
                })
                .collect(),
            false,
        );
        assert_eq!(picker.visible_item(MAX_ROWS - 1), Some(picker.hits.len()));
        assert!(picker.scrolls());

        let track = picker.scrollbar_track(koru_draw::theme::PANEL_W);
        let thumb = picker.scrollbar_thumb(koru_draw::theme::PANEL_W);
        picker.press_scrollbar(koru_draw::theme::PANEL_W, thumb.y + thumb.h * 0.5);
        picker.drag_scrollbar(koru_draw::theme::PANEL_W, track.y + track.h + 100.0);
        assert_eq!(picker.first, picker.max_first());
        assert!(picker.stop_scrollbar_drag());
    }

    fn choice(title: &str) -> DocumentChoice {
        DocumentChoice {
            target: DocumentTarget {
                document: DocumentId::new(),
                node: None,
            },
            title: title.to_owned(),
            breadcrumb: String::new(),
            is_file: false,
            folder: None,
        }
    }

    fn heading(text: &str, level: u8) -> HeadingChoice {
        HeadingChoice {
            node: NodeId::new(),
            level,
            text: text.to_owned(),
        }
    }

    /// Type `@des`, highlight a document, type `#`.
    fn in_headings(hits: Vec<DocumentChoice>, sel: usize) -> EntityPicker {
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.refilter(Trigger::at_start(), "des");
        picker.set_results(hits, false);
        picker.sel = sel;
        picker.refilter(Trigger::at_start(), "des#");
        picker
    }

    /// **The whole reason the stage is derived from the query.** The query is
    /// recomputed from the row's text every frame, so a stage set by the `#`
    /// keystroke would outlive the `#` — and the person would be stuck in a
    /// list of headings with no way back that they could see.
    #[test]
    fn backspacing_over_the_hash_returns_to_the_document_list_with_the_same_row_highlighted() {
        let hits = vec![choice("Alpha"), choice("Design"), choice("Gamma")];
        let mut picker = in_headings(hits, 1);
        assert!(picker.headings().is_some(), "the `#` opened the stage");

        picker.refilter(Trigger::at_start(), "des");

        assert!(picker.headings().is_none(), "the stage went with the `#`");
        assert_eq!(picker.sel, 1, "and the highlight came back to where it was");
    }

    /// A document search can still be in flight when `#` is typed. Letting a
    /// late answer re-point the anchor would move the link somewhere the person
    /// never chose, and nothing on screen would say so.
    #[test]
    fn a_late_document_search_answer_does_not_re_point_the_anchor() {
        let hits = vec![choice("Alpha"), choice("Design")];
        let chosen = hits[1].target.document;
        let mut picker = in_headings(hits, 1);

        // The answer everyone was waiting for turns up now, with a different
        // set of documents in a different order.
        picker.set_results(vec![choice("Zulu"), choice("Yankee")], false);
        let node = heading("Rollout", 2);
        picker.set_headings(chosen, vec![node.clone()], true);

        let Outcome::Commit(spec) = picker.choose(0) else {
            panic!("a heading commits")
        };
        let target = spec.document.expect("a document target");
        assert_eq!(
            target.document, chosen,
            "still the document that was picked"
        );
        assert_eq!(target.node, Some(node.node));
    }

    /// `@#` with nothing typed before it is this page's own headings.
    #[test]
    fn a_bare_hash_anchors_on_the_current_document() {
        let here = choice("This page");
        let document = here.target.document;
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.current_document = Some(here);

        picker.refilter(Trigger::at_start(), "#");

        assert_eq!(picker.take_heading_request(), Some(document));
        assert_eq!(
            picker.headings().map(|h| h.anchor.target.document),
            Some(document)
        );
    }

    /// Decision 4: nothing is lost by having tried.
    #[test]
    fn a_document_with_no_headings_commits_the_document_level_pill() {
        let hits = vec![choice("Design")];
        let document = hits[0].target.document;
        let mut picker = in_headings(hits, 0);
        picker.set_headings(document, Vec::new(), true);

        let Outcome::Commit(spec) = picker.choose(0) else {
            panic!("the empty row still commits")
        };
        let target = spec.document.expect("a document target");
        assert_eq!(target.document, document);
        assert_eq!(
            target.node, None,
            "a document-level pill, not a broken deep link"
        );
        assert_eq!(spec.label, "Design");
    }

    /// Filtering headings is local. A round trip per keystroke inside a list
    /// already in hand would put the store in front of typing.
    #[test]
    fn text_after_the_hash_filters_headings_without_a_second_request() {
        let hits = vec![choice("Design")];
        let document = hits[0].target.document;
        let mut picker = in_headings(hits, 0);
        assert_eq!(picker.take_heading_request(), Some(document));
        picker.set_headings(
            document,
            vec![heading("Rollout", 2), heading("Rollback", 2)],
            true,
        );

        picker.refilter(Trigger::at_start(), "des#rollb");

        assert_eq!(picker.take_heading_request(), None, "no second round trip");
        let shown = &picker.headings().expect("still in the stage").shown;
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].text, "Rollback");
    }

    /// The document search must be asked for the half before the `#`, or the
    /// hits the anchor came from are cleared by an answer to "des#roll".
    #[test]
    fn the_document_query_excludes_everything_from_the_hash_onward() {
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_context(
            WorkspaceId::new(),
            vec![WorkspaceChoice {
                profile: ProfileId::new(),
                profile_name: "Profile".into(),
                id: WorkspaceId::new(),
                name: "Workspace".into(),
            }],
        );
        picker.set_results(vec![choice("Design")], false);
        picker.sel = 0;
        picker.refilter(Trigger::at_start(), "des#roll");

        // Whatever else it asks for, it never asks for the text after the `#`.
        if let Some(request) = picker.take_request() {
            assert_eq!(request.query, "des");
        }
    }

    /// An answer for a document the person has moved off must not appear.
    #[test]
    fn the_heading_stage_ignores_an_outline_for_another_document() {
        let hits = vec![choice("Design")];
        let mut picker = in_headings(hits, 0);

        let accepted = picker.set_headings(DocumentId::new(), vec![heading("Elsewhere", 1)], true);

        assert!(!accepted);
        assert!(
            picker
                .headings()
                .expect("still in the stage")
                .shown
                .is_empty()
        );
    }

    // ------------------------------------------- the host-fed section

    fn extra(id: &str, title: &str, note: Option<&str>) -> ExtraChoice {
        ExtraChoice {
            id: id.to_owned(),
            face: None,
            title: title.to_owned(),
            note: note.map(str::to_owned),
            folder: None,
        }
    }

    /// A section as a host feeds it: three choices, the second with a note.
    fn section() -> ExtraSection {
        ExtraSection {
            label: "Bot".into(),
            role: "host.role".into(),
            icon: Some(koru_draw::icons::ROBOT),
            choices: vec![
                extra("id-cfo", "CFO", None),
                extra("id-legal", "Legal", Some("Paused")),
                extra("id-chief", "Chief of staff", None),
            ],
            ..Default::default()
        }
    }

    /// A mention picker with two documents listed, as the `@` opens it.
    fn mention_picker() -> EntityPicker {
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_results(vec![choice("Charter"), choice("Ledger")], false);
        picker
    }

    /// Everything a frame of the picker publishes: each record's name, kind,
    /// parent and bounds, in order.
    fn published(
        picker: &mut EntityPicker,
    ) -> Vec<(&'static str, &'static str, Option<usize>, [i64; 4])> {
        let mut engine = koru_draw::text::TextEngine::new();
        let mut scene = vello::Scene::new();
        let root = vello::kurbo::Affine::IDENTITY;
        let frame = koru_draw::inspect::Frame::begin(
            1,
            root,
            koru_draw::scene::rect(0.0, 0.0, 600.0, 600.0),
        );
        crate::components::draw::draw_standalone_entity_picker(
            &mut scene,
            root,
            &mut engine,
            picker,
            (12.0, 20.0),
            None,
        );
        frame
            .finish()
            .records
            .iter()
            .map(|record| {
                (
                    record.name,
                    record.kind,
                    record.parent,
                    record.bounds.map(|value| (value * 100.0).round() as i64),
                )
            })
            .collect()
    }

    /// The rows the keyboard stops on, walking Down from the top until it
    /// is back where it began, with what choosing each would do.
    fn keyboard_stops(picker: &mut EntityPicker) -> Vec<(usize, String)> {
        let mut stops = Vec::new();
        let start = picker.sel;
        loop {
            stops.push((picker.sel, format!("{:?}", picker.choose(picker.sel))));
            assert!(matches!(
                picker.key(Some(NamedKey::ArrowDown)),
                Outcome::Consumed
            ));
            if picker.sel == start || stops.len() > 32 {
                return stops;
            }
        }
    }

    /// **The host's choices stand above the documents**, in the host's
    /// order, then the documents, then the pinned create row; a choice
    /// commits a mention carrying the host's id under the section's role,
    /// and a document commits a document exactly as before.
    #[test]
    fn bot_mention_picker_lists_the_hosts_choices_above_the_documents() {
        let mut picker = mention_picker();
        assert!(picker.set_extras(section()));
        assert_eq!(picker.lead(), 3);
        assert_eq!(
            picker.row_count(),
            6,
            "three choices, two pages, the add row"
        );
        assert_eq!(
            (0..7)
                .map(|row| picker.visible_item(row))
                .collect::<Vec<_>>(),
            vec![Some(0), Some(1), Some(2), Some(3), Some(4), Some(5), None]
        );
        for (row, (id, title)) in [
            ("id-cfo", "CFO"),
            ("id-legal", "Legal"),
            ("id-chief", "Chief of staff"),
        ]
        .into_iter()
        .enumerate()
        {
            let Outcome::Commit(spec) = picker.choose(row) else {
                panic!("a choice commits")
            };
            assert_eq!(spec.kind, koru_draw::pill::PillKind::Mention);
            assert_eq!(spec.label, title);
            assert_eq!(spec.document, None);
            assert_eq!(
                spec.mention,
                Some(MentionTarget {
                    role: "host.role".into(),
                    id: id.into()
                })
            );
        }
        for (row, title) in [(3, "Charter"), (4, "Ledger")] {
            let Outcome::Commit(spec) = picker.choose(row) else {
                panic!("a document commits")
            };
            assert_eq!(spec.kind, koru_draw::pill::PillKind::Document);
            assert_eq!(spec.label, title);
            assert_eq!(spec.mention, None);
            assert!(spec.document.is_some());
        }
        assert!(matches!(picker.choose(5), Outcome::NewPage(_)));
        assert!(matches!(picker.choose(6), Outcome::Consumed));

        // Drawn: one named row per choice, above the footer, in the panel.
        let records = published(&mut picker);
        let rows: Vec<_> = records
            .iter()
            .filter(|record| record.0 == "EntityExtraChoice")
            .collect();
        assert_eq!(rows.len(), 3);
        assert!(rows.windows(2).all(|pair| pair[0].3[1] < pair[1].3[1]));
        let footer = records
            .iter()
            .find(|record| record.0 == "ScopeFooter")
            .expect("the scope footer");
        assert!(rows.iter().all(|row| row.3[1] < footer.3[1]));
    }

    /// **What is typed after `@` filters both lists**: the section here, by
    /// title — a title that starts with it before one that only contains
    /// it — and the documents through the search, which is asked for the
    /// same words.
    #[test]
    fn bot_mention_picker_filters_the_section_by_what_is_typed() {
        let mut picker = mention_picker();
        picker.set_context(WorkspaceId::new(), Vec::new());
        picker.take_request();
        assert!(picker.set_extras(section()));

        picker.refilter(Trigger::at_start(), "c");
        assert_eq!(
            picker
                .extra_shown
                .iter()
                .map(|choice| choice.title.as_str())
                .collect::<Vec<_>>(),
            vec!["CFO", "Chief of staff"]
        );
        assert_eq!(picker.sel, 0, "the first match is highlighted");
        assert_eq!(
            picker.take_request().map(|request| request.query),
            Some("c".to_owned()),
            "the documents are searched for the same words"
        );

        picker.refilter(Trigger::at_start(), "STAFF");
        assert_eq!(
            picker.extra_shown,
            vec![extra("id-chief", "Chief of staff", None)]
        );

        picker.refilter(Trigger::at_start(), "zzz");
        assert_eq!(picker.lead(), 0);
        assert!(
            matches!(picker.choose(0), Outcome::Commit(spec) if spec.mention.is_none()),
            "with no choice left the first row is the first document"
        );

        // Narrowing the search to documents asks for documents.
        picker.refilter(Trigger::at_start(), "doc:c");
        assert_eq!(picker.lead(), 0);

        picker.refilter(Trigger::at_start(), "");
        assert_eq!(picker.lead(), 3, "nothing typed lists them all again");
    }

    /// A choice's note travels to its row: a paused one says so, the others
    /// say nothing, and filtering keeps it.
    #[test]
    fn bot_mention_picker_keeps_a_choices_note() {
        let mut picker = mention_picker();
        assert!(picker.set_extras(section()));
        assert_eq!(
            picker
                .extra_shown
                .iter()
                .map(|choice| choice.note.as_deref())
                .collect::<Vec<_>>(),
            vec![None, Some("Paused"), None]
        );
        picker.refilter(Trigger::at_start(), "leg");
        assert_eq!(picker.extra_shown[0].note.as_deref(), Some("Paused"));
        // A noted choice is still a choice: it commits like any other.
        assert!(matches!(
            picker.choose(0),
            Outcome::Commit(spec) if spec.mention.as_ref().is_some_and(|target| target.id == "id-legal")
        ));
        // And its row draws (the note beside the section's label).
        assert_eq!(
            published(&mut picker)
                .iter()
                .filter(|record| record.0 == "EntityExtraChoice")
                .count(),
            1
        );
    }

    /// **A picker with no choices is exactly the picker there was**: never
    /// fed, fed an empty section, or fed a section whose list is empty, it
    /// publishes the same tree, has the same rows and height, stops the
    /// keyboard on the same rows and commits the same things.
    #[test]
    fn bot_mention_picker_with_no_choices_is_exactly_todays_picker() {
        let hits = vec![choice("Charter"), choice("Ledger")];
        let fresh = || {
            let mut picker = EntityPicker::new(Trigger::at_start());
            picker.refilter(Trigger::at_start(), "zzz");
            picker.set_results(hits.clone(), false);
            picker
        };
        let mut never_fed = fresh();
        let mut fed_nothing = fresh();
        assert!(
            !fed_nothing.set_extras(ExtraSection::default()),
            "an empty section changes nothing, and says so"
        );
        let mut fed_an_empty_list = fresh();
        fed_an_empty_list.set_extras(ExtraSection {
            choices: Vec::new(),
            ..section()
        });
        let mut filtered_to_nothing = fresh();
        assert!(filtered_to_nothing.set_extras(section()));

        let tree = published(&mut never_fed);
        assert!(tree.iter().all(|record| record.0 != "EntityExtraChoice"));
        let stops = keyboard_stops(&mut never_fed);
        assert_eq!(stops.len(), 3, "two documents and the add row");
        let rows: Vec<_> = (0..MAX_ROWS + 1)
            .map(|row| never_fed.visible_item(row))
            .collect();
        for other in [
            &mut fed_nothing,
            &mut fed_an_empty_list,
            &mut filtered_to_nothing,
        ] {
            assert_eq!(other.lead(), 0);
            assert_eq!(other.row_count(), never_fed.row_count());
            assert_eq!(other.height(), never_fed.height());
            assert_eq!(other.scrolls(), never_fed.scrolls());
            assert_eq!(
                (0..MAX_ROWS + 1)
                    .map(|row| other.visible_item(row))
                    .collect::<Vec<_>>(),
                rows
            );
            assert_eq!(published(other), tree);
            assert_eq!(keyboard_stops(other), stops);
        }
    }

    /// **The keyboard walks both lists in order**: Down from the first
    /// choice through the last, into the documents, onto the add row and
    /// round again; Up the other way; Enter (and Tab) picks what is
    /// highlighted; Escape closes the panel and leaves the text.
    #[test]
    fn bot_mention_picker_keyboard_walks_choices_then_documents() {
        let mut picker = mention_picker();
        assert!(picker.set_extras(section()));
        assert_eq!(picker.sel, 0);
        let stops = keyboard_stops(&mut picker);
        assert_eq!(
            stops.iter().map(|(row, _)| *row).collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4, 5]
        );
        assert!(
            stops[..3]
                .iter()
                .all(|(_, outcome)| outcome.contains("Mention"))
        );
        assert!(
            stops[3..5]
                .iter()
                .all(|(_, outcome)| outcome.contains("Document"))
        );
        assert!(stops[5].1.starts_with("NewPage"));

        assert!(matches!(
            picker.key(Some(NamedKey::ArrowUp)),
            Outcome::Consumed
        ));
        assert_eq!(picker.sel, 5, "Up from the first row wraps to the last");
        picker.key(Some(NamedKey::ArrowUp));
        picker.key(Some(NamedKey::ArrowUp));
        picker.key(Some(NamedKey::ArrowUp));
        assert_eq!(picker.sel, 2);
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Enter)) else {
            panic!("Enter picks the highlighted choice")
        };
        assert_eq!(spec.label, "Chief of staff");
        picker.key(Some(NamedKey::ArrowDown));
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Tab)) else {
            panic!("Tab picks, as Enter does")
        };
        assert_eq!(spec.label, "Charter");

        let mut engine = TextEngine::new();
        let mut overlay = crate::components::Overlay::Entity(picker);
        assert!(matches!(
            overlay.key(
                &mut engine,
                &Key::Named(NamedKey::Escape),
                None,
                ModifiersState::empty()
            ),
            Outcome::Close
        ));
    }

    /// More choices and documents than fit scroll as one list, the add row
    /// pinned under them, and the highlight is kept in view.
    #[test]
    fn bot_mention_picker_scrolls_choices_and_documents_as_one_list() {
        let mut picker = EntityPicker::new(Trigger::at_start());
        picker.set_results(
            (0..6).map(|i| choice(&format!("Page {i}"))).collect(),
            false,
        );
        assert!(picker.set_extras(section()));
        assert_eq!(picker.row_count(), MAX_ROWS);
        assert!(picker.scrolls());
        assert_eq!(
            picker.visible_item(MAX_ROWS - 1),
            Some(9),
            "the add row is pinned"
        );
        for _ in 0..8 {
            picker.key(Some(NamedKey::ArrowDown));
        }
        assert_eq!(picker.sel, 8, "the last document");
        assert_eq!(picker.first, 3, "scrolled so it shows");
        assert_eq!(picker.visible_item(0), Some(3));
        picker.key(Some(NamedKey::ArrowDown));
        picker.key(Some(NamedKey::ArrowDown));
        assert_eq!(
            (picker.sel, picker.first),
            (0, 0),
            "round to the first choice"
        );
    }

    /// The section may arrive after the picker opened. The highlight stays
    /// on what it was on; an identical section is not a change.
    #[test]
    fn bot_mention_picker_keeps_the_highlight_when_the_section_arrives() {
        let mut picker = mention_picker();
        picker.key(Some(NamedKey::ArrowDown));
        assert_eq!(picker.sel, 1, "on Ledger");
        assert!(picker.set_extras(section()));
        assert_eq!(picker.sel, 4, "still on Ledger, under three choices");
        assert!(!picker.set_extras(section()), "the same section again");

        picker.sel = 1;
        let mut renamed = section();
        renamed.choices.remove(0);
        assert!(picker.set_extras(renamed));
        assert_eq!(picker.sel, 0, "still on Legal, found by its id");
        assert_eq!(picker.extra_shown[0].id, "id-legal");
    }

    /// Only the mention picker takes a section: a move chooses where a
    /// selection goes and a standalone link chooses a document.
    #[test]
    fn bot_mention_picker_section_is_the_mention_pickers_alone() {
        let mut engine = TextEngine::new();
        let mut moving = EntityPicker::for_move(&mut engine, Trigger::at_start(), "");
        assert!(!moving.set_extras(section()));
        assert_eq!(moving.lead(), 0);
        let mut linking = EntityPicker::for_link(&mut engine);
        assert!(!linking.set_extras(section()));
        assert_eq!(linking.lead(), 0);
        assert!(linking.extras.is_empty());
    }

    #[test]
    fn assignment_pick_requests_a_composer_and_hash_commits_only_the_link() {
        let mut picker = mention_picker();
        picker.set_extras(ExtraSection {
            role: ASSIGN_BOT.into(),
            ..section()
        });
        picker.refilter(Trigger::at_start(), "cf");
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Enter)) else {
            panic!()
        };
        assert_eq!(spec.mention.unwrap().role, ASSIGN_BOT);
        picker.refilter(Trigger::at_start(), "cf#");
        assert!(matches!(picker.stage, Stage::BotThreads(_)));
        assert_eq!(picker.take_bot_thread_request().as_deref(), Some("id-cfo"));
        assert!(picker.take_bot_thread_request().is_none());
        assert!(!picker.set_bot_threads("id-legal", Ok(Vec::new())));
        assert!(picker.set_bot_threads(
            "id-cfo",
            Ok(vec![
                extra("first", "Plans", None),
                extra("second", "Budget", None)
            ])
        ));
        picker.refilter(Trigger::at_start(), "cf#bud");
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Enter)) else {
            panic!()
        };
        let mention = spec.mention.unwrap();
        assert_eq!(mention.role, koru_core::attributes::ROLE_BOT_ASSIGNMENT);
        assert_eq!(mention.id, "second");
        picker.refilter(Trigger::at_start(), "cf");
        assert!(matches!(picker.stage, Stage::Documents));
        assert_eq!(picker.extra_shown[picker.sel].id, "id-cfo");
    }

    /// `#` looks inside the highlighted document. A choice of the section
    /// is not a document: there the `#` stays text, and on a document
    /// under the section it still opens that document's headings.
    #[test]
    fn bot_mention_picker_hash_looks_inside_documents_only() {
        let mut picker = mention_picker();
        assert!(picker.set_extras(section()));
        let ledger = picker.hits[1].target.document;

        picker.sel = 0;
        picker.refilter(Trigger::at_start(), "c#");
        assert!(picker.headings().is_none(), "a choice has no headings");

        picker.refilter(Trigger::at_start(), "");
        picker.sel = 4;
        picker.refilter(Trigger::at_start(), "l#");
        assert_eq!(
            picker
                .headings()
                .map(|headings| headings.anchor.target.document),
            Some(ledger)
        );
        assert_eq!(picker.lead(), 0, "the heading stage lists headings only");
        picker.refilter(Trigger::at_start(), "l");
        assert_eq!(picker.sel, picker.lead() + 1, "back on Ledger");
    }

    // ------------------------------------------------ several sections

    /// What a window feeds: the *New chat* row, the Bots, and a list that
    /// stays out until what is typed asks for it.
    fn sections() -> Vec<ExtraSection> {
        vec![
            ExtraSection {
                label: "Koru AI".into(),
                role: NEW_CHAT.into(),
                icon: Some(koru_draw::icons::SPARKLE),
                choices: vec![extra("new", "New chat", None)],
                ..Default::default()
            },
            ExtraSection {
                role: ASSIGN_BOT.into(),
                ..section()
            },
            ExtraSection {
                label: "Chat".into(),
                role: koru_core::attributes::ROLE_CHAT.into(),
                icon: Some(koru_draw::icons::SPARKLE),
                choices: vec![
                    extra("chat-pricing", "Pricing review", None),
                    extra("chat-launch", "Launch plan", None),
                ],
                show_when_empty: false,
            },
        ]
    }

    /// The Bot-conversation stage's rows, by title.
    fn thread_rows(picker: &EntityPicker) -> Vec<&str> {
        let Stage::BotThreads(threads) = &picker.stage else {
            panic!("the Bot's conversations are listed")
        };
        threads.shown.iter().map(|row| row.title.as_str()).collect()
    }

    fn link_to(bot: &str) -> String {
        koru_i18n::fill(
            koru_i18n::t(koru_i18n::current(), koru_i18n::Key::ObjectLinkToBot),
            &[bot],
        )
    }

    /// **`#` on a Bot the person arrowed to lists that Bot's conversations
    /// with nothing typed.** A bare `@#`, where the highlight only rests on
    /// the first Bot, is still this page's own headings.
    #[test]
    fn hash_on_an_arrowed_bot_with_nothing_typed_lists_its_conversations() {
        let here = choice("This page");
        let document = here.target.document;
        let mut picker = mention_picker();
        picker.current_document = Some(here);
        assert!(picker.set_extras(sections()));
        assert_eq!(picker.sel, 1, "resting on the first Bot");

        picker.refilter(Trigger::at_start(), "#");
        assert_eq!(
            picker.headings().map(|h| h.anchor.target.document),
            Some(document),
            "nobody chose a Bot: this page's headings"
        );

        picker.refilter(Trigger::at_start(), "");
        picker.key(Some(NamedKey::ArrowDown));
        assert_eq!(picker.extra_shown[picker.sel].id, "id-legal");
        picker.refilter(Trigger::at_start(), "#");
        assert!(matches!(picker.stage, Stage::BotThreads(_)));
        assert_eq!(
            picker.take_bot_thread_request().as_deref(),
            Some("id-legal")
        );

        // Arrowed onto a page instead: that page's headings, as before.
        picker.refilter(Trigger::at_start(), "");
        for _ in 0..3 {
            picker.key(Some(NamedKey::ArrowDown));
        }
        assert!(picker.sel >= picker.lead(), "on a page");
        picker.refilter(Trigger::at_start(), "#");
        assert!(picker.headings().is_some());
    }

    /// ***Link to {Bot}* is row 0 the moment the stage opens**: while the
    /// conversations load, when the read fails, when the Bot has none, and
    /// above them when it has some. The line that says where the read
    /// stands is never a stop, and Enter on the row links the Bot.
    #[test]
    fn link_to_bot_is_row_0_in_every_load_state_and_commits_the_bot() {
        let open = || {
            let mut picker = mention_picker();
            picker.set_extras(sections());
            picker.refilter(Trigger::at_start(), "cf");
            picker.refilter(Trigger::at_start(), "cf#");
            assert_eq!(picker.take_bot_thread_request().as_deref(), Some("id-cfo"));
            picker
        };
        let link = link_to("CFO");

        // Loading.
        let mut picker = open();
        assert_eq!(thread_rows(&picker), [link.as_str()]);
        assert_eq!(picker.row_count(), 2, "the row, and the line under it");
        picker.key(Some(NamedKey::ArrowDown));
        assert_eq!(picker.sel, 0, "the status line is not a stop");
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Enter)) else {
            panic!("Enter links the Bot while its conversations load")
        };
        let mention = spec.mention.expect("a Bot");
        assert_eq!(
            (mention.role.as_str(), mention.id.as_str()),
            (koru_core::attributes::ROLE_BOT, "id-cfo")
        );
        assert_eq!(spec.label, "CFO", "captioned by the Bot's name");

        // The read failed.
        let mut picker = open();
        assert!(picker.set_bot_threads("id-cfo", Err("unavailable".into())));
        assert_eq!(thread_rows(&picker), [link.as_str()]);
        assert_eq!(picker.row_count(), 2);

        // No conversations.
        let mut picker = open();
        assert!(picker.set_bot_threads("id-cfo", Ok(Vec::new())));
        assert_eq!(thread_rows(&picker), [link.as_str()]);
        assert_eq!(picker.row_count(), 2);

        // Some: the row, then them, and no status line.
        let mut picker = open();
        assert!(picker.set_bot_threads(
            "id-cfo",
            Ok(vec![
                extra("first", "Plans", None),
                extra("second", "Budget", None)
            ])
        ));
        assert_eq!(thread_rows(&picker), [link.as_str(), "Plans", "Budget"]);
        assert_eq!(picker.row_count(), 3);
        assert_eq!(picker.sel, 0);
        picker.key(Some(NamedKey::ArrowDown));
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Enter)) else {
            panic!("Enter chooses the conversation")
        };
        assert_eq!(
            spec.mention.expect("a conversation").role,
            koru_core::attributes::ROLE_BOT_ASSIGNMENT
        );
    }

    /// Text typed after the `#` filters the link row like any other: it
    /// answers to the Bot's name and to its own words, and to nothing else.
    #[test]
    fn text_after_the_hash_filters_the_link_to_bot_row() {
        let mut picker = mention_picker();
        picker.set_extras(sections());
        picker.refilter(Trigger::at_start(), "cf");
        picker.refilter(Trigger::at_start(), "cf#");
        picker.take_bot_thread_request();
        picker.set_bot_threads("id-cfo", Ok(vec![extra("second", "Budget", None)]));
        let link = link_to("CFO");

        picker.refilter(Trigger::at_start(), "cf#cfo");
        assert_eq!(thread_rows(&picker), [link.as_str()]);
        let words = link.to_lowercase();
        let word = words.split_whitespace().next().expect("a word");
        picker.refilter(Trigger::at_start(), &format!("cf#{word}"));
        assert_eq!(thread_rows(&picker)[0], link);
        picker.refilter(Trigger::at_start(), "cf#bud");
        assert_eq!(thread_rows(&picker), ["Budget"]);
        picker.refilter(Trigger::at_start(), "cf#zzz");
        assert!(thread_rows(&picker).is_empty());
    }

    fn shown(picker: &EntityPicker) -> Vec<(&str, &str)> {
        (0..picker.lead())
            .map(|row| {
                (
                    picker.section_of(row).expect("a section row").role.as_str(),
                    picker.extra_shown[row].title.as_str(),
                )
            })
            .collect()
    }

    /// **Nothing typed lists New chat, the Bots and the pages**, and the
    /// highlight starts where it started before the New chat row existed:
    /// on the first Bot, so `@` and Enter still assigns. New chat is one Up
    /// arrow away. A list that does not show itself is not there at all.
    #[test]
    fn object_picker_with_nothing_typed_lists_new_chat_bots_and_pages() {
        let mut picker = mention_picker();
        assert!(picker.set_extras(sections()));
        assert_eq!(
            shown(&picker),
            vec![
                (NEW_CHAT, "New chat"),
                (ASSIGN_BOT, "CFO"),
                (ASSIGN_BOT, "Legal"),
                (ASSIGN_BOT, "Chief of staff"),
            ]
        );
        assert_eq!(picker.row_count(), 7, "four rows, two pages, the add row");
        assert_eq!(picker.sel, 1, "the highlight rests on the first Bot");
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Enter)) else {
            panic!("Enter chooses")
        };
        let mention = spec.mention.expect("a Bot");
        assert_eq!(
            (mention.role.as_str(), mention.id.as_str()),
            (ASSIGN_BOT, "id-cfo")
        );

        assert!(matches!(
            picker.key(Some(NamedKey::ArrowUp)),
            Outcome::Consumed
        ));
        assert_eq!(picker.sel, 0);
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Enter)) else {
            panic!("Enter chooses")
        };
        assert_eq!(spec.mention.expect("the action").role, NEW_CHAT);

        // No Bots: the highlight rests on the first page instead.
        let mut pages = mention_picker();
        let mut fed = sections();
        fed.remove(1);
        assert!(pages.set_extras(fed));
        assert_eq!(shown(&pages), vec![(NEW_CHAT, "New chat")]);
        assert_eq!(pages.sel, 1);
        let Outcome::Commit(spec) = pages.choose(pages.sel) else {
            panic!("a page commits")
        };
        assert_eq!(spec.label, "Charter");
        assert!(spec.mention.is_none());

        // The same sections again are not a change, and the highlight a
        // person moved stays on what it was on when a list fills in.
        assert!(!picker.set_extras(sections()));
        picker.sel = 2;
        let mut more = sections();
        more[1].choices.insert(0, extra("id-ops", "Ops", None));
        assert!(picker.set_extras(more));
        assert_eq!(picker.extra_shown[picker.sel].id, "id-legal");
    }

    /// **Typed text searches every section**, each in the host's order, and
    /// a row commits under its own section's role — which is what makes a
    /// chat row a link to that chat and a Bot row an assignment.
    #[test]
    fn object_picker_filters_every_section_and_commits_under_each_role() {
        let mut picker = mention_picker();
        assert!(picker.set_extras(sections()));

        picker.refilter(Trigger::at_start(), "l");
        assert_eq!(
            shown(&picker),
            vec![
                (ASSIGN_BOT, "Legal"),
                (koru_core::attributes::ROLE_CHAT, "Launch plan"),
            ]
        );
        assert_eq!(picker.sel, 0);

        picker.refilter(Trigger::at_start(), "pr");
        assert_eq!(
            shown(&picker),
            vec![(koru_core::attributes::ROLE_CHAT, "Pricing review")],
            "New chat hides when what is typed is not it"
        );
        let Outcome::Commit(spec) = picker.key(Some(NamedKey::Enter)) else {
            panic!("Enter chooses")
        };
        assert_eq!(spec.label, "Pricing review");
        assert_eq!(
            spec.mention,
            Some(MentionTarget {
                role: koru_core::attributes::ROLE_CHAT.into(),
                id: "chat-pricing".into()
            })
        );

        // `#` looks inside a Bot or a page; on a chat it is a character.
        picker.refilter(Trigger::at_start(), "pr#");
        assert!(matches!(picker.stage, Stage::Documents));
        picker.refilter(Trigger::at_start(), "cf");
        picker.refilter(Trigger::at_start(), "cf#");
        assert!(matches!(picker.stage, Stage::BotThreads(_)));
        assert_eq!(picker.take_bot_thread_request().as_deref(), Some("id-cfo"));
    }

    /// **The New chat row answers to its label and to `chat`**, and then
    /// takes the highlight. It answers to the start of a word, never to a
    /// letter inside one, and to `chat` whatever language its label is in.
    #[test]
    fn object_picker_new_chat_answers_to_its_label_and_to_chat_in_any_language() {
        let mut picker = mention_picker();
        assert!(picker.set_extras(sections()));
        for typed in ["c", "ch", "chat", "n", "new", "new chat", "CHAT"] {
            picker.refilter(Trigger::at_start(), typed);
            assert_eq!(
                shown(&picker).first(),
                Some(&(NEW_CHAT, "New chat")),
                "{typed:?} did not find New chat"
            );
            assert_eq!(picker.sel, 0, "{typed:?}: it takes the highlight");
        }
        for typed in ["a", "e", "hat", "ew", "chats", "pr"] {
            picker.refilter(Trigger::at_start(), typed);
            assert!(
                shown(&picker).iter().all(|(role, _)| *role != NEW_CHAT),
                "{typed:?} listed New chat"
            );
        }

        let mut french = mention_picker();
        let mut fed = sections();
        fed[0].choices = vec![extra("new", "Nouvelle discussion", None)];
        assert!(french.set_extras(fed));
        for typed in ["chat", "ch", "nouv", "disc"] {
            french.refilter(Trigger::at_start(), typed);
            assert_eq!(
                shown(&french).first(),
                Some(&(NEW_CHAT, "Nouvelle discussion")),
                "{typed:?} did not find the row"
            );
        }
        french.refilter(Trigger::at_start(), "ouv");
        assert!(shown(&french).iter().all(|(role, _)| *role != NEW_CHAT));
    }

    /// **`doc:` and `file:` ask for documents**, so they hide every section,
    /// the New chat row with them.
    #[test]
    fn object_picker_a_kind_query_hides_every_section() {
        let mut picker = mention_picker();
        assert!(picker.set_extras(sections()));
        for typed in ["doc:", "doc:ch", "file:", "file:l", "DOC:pr"] {
            picker.refilter(Trigger::at_start(), typed);
            assert_eq!(picker.lead(), 0, "{typed:?} listed a section row");
        }
        picker.refilter(Trigger::at_start(), "");
        assert_eq!(picker.lead(), 4);
        assert_eq!(picker.sel, 1);
    }
}
