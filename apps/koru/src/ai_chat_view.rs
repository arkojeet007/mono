// SPDX-License-Identifier: MPL-2.0

//! AI chat hosted as a main-window tab.
//!
//! A thin wrapper around [`koru_ai_ui::ChatSurface`] so the container can treat
//! it like any other [`TabView`] arm. It starts a fresh chat, attaches
//! workspace context, and deliberately does not pre-attach the active
//! document.

use koru_ai_ui::{ChatId, ChatSurface, OpenAiCredentialRequest, WorkingFolderRequest};
use koru_core::schema::WorkspaceDoc;
use koru_draw::geometry::Rect;
use koru_store_core::DocumentId;
use koru_workspace::Workspace;
use koru_workspace_host::View;
use vello::Scene;
use vello::kurbo::Affine;
use winit::event::MouseScrollDelta;
use winit::keyboard::{Key, ModifiersState};
use winit::window::CursorIcon;

pub struct AiChatView {
    /// **Boxed.** A chat surface is about 41 KB, and a tab is moved by value
    /// through the restore path and the pane tree: unboxed, every [`TabView`]
    /// was the surface's size, and rebuilding a saved chat tab at startup
    /// stacked enough copies to overflow the window thread's 1 MB stack
    /// (2026-11-02). One pointer here keeps every tab small.
    surface: Box<ChatSurface>,
    diagrams: crate::chat_diagrams::ChatDiagrams,
    /// What the tab strip last read off the chat (D22), kept so the
    /// container's pass is a comparison and nothing more until it changes.
    face: ChatFace,
    /// What the tab's mark says (D83), as the window's status pass last
    /// decided — the tab strip draws it without asking again.
    status: koru_chats_ui::ChatStatus,
    /// Reduced motion: the ring holds still.
    still: bool,
    /// **Boxed.** The Code worktree header, right-hand Files pane, their lazy
    /// text engine, and cached viewport/pointer coordinates live behind one
    /// pointer so `AiChatView` (<= 256 bytes) and `BotView` (<= 2304 bytes)
    /// stay small enough to move by value on the window thread.
    code: Box<CodeTabChrome>,
    /// The paragraph this chat was started from (`/chat`), until its first
    /// message is accepted or the tab moves on ([`Self::take_origin_link`]).
    /// **Boxed** for the reason the surface is: a tab is moved by value.
    origin: Option<Box<HeldOrigin>>,
}

/// **The paragraph a chat was started from** (`/chat`, the `@` picker's *New
/// chat* row): where the link to the chat is written once the chat has a
/// message in it (ADR-000-objectlinks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PassageOrigin {
    pub workspace: koru_core::WorkspaceId,
    pub document: koru_core::DocumentId,
    pub node: koru_core::NodeId,
}

/// An origin and the chat it is waiting on. The chat is not known when the
/// tab opens — a new chat's stand-in appears once the surface has booted —
/// so it is bound the first time the surface shows one.
struct HeldOrigin {
    origin: PassageOrigin,
    chat: Option<ChatId>,
}

/// **One look at a tab that holds an origin**: bind the origin to the chat
/// the tab shows the first time it shows one, drop it when the tab shows
/// another, and hand it over with the first message the service accepted for
/// that chat. `accepted` is asked only while the origin still stands, so a
/// first message is never taken from a surface for an origin already gone.
fn origin_link(
    held: &mut Option<Box<HeldOrigin>>,
    shown: Option<ChatId>,
    accepted: impl FnOnce() -> Option<koru_ai_ui::FirstTurn>,
) -> Option<(PassageOrigin, koru_ai_ui::FirstTurn)> {
    let waiting = held.as_mut()?;
    match (waiting.chat, shown) {
        // Nothing shown yet: the surface is still booting.
        (None, None) => return None,
        (None, Some(chat)) => waiting.chat = Some(chat),
        (Some(was), now) if now != Some(was) => {
            *held = None;
            return None;
        }
        _ => {}
    }
    let bound = waiting.chat;
    let first = accepted()?;
    if bound != Some(first.chat) {
        return None;
    }
    held.take().map(|held| (held.origin, first))
}

/// Worktree header and right-hand Files explorer chrome attached to a Code chat tab.
struct CodeTabChrome {
    /// Viewport size cached so a worktree header can reserve its top strip.
    viewport: (f32, f32),
    /// Worktree / session header state when this chat belongs to a Code project (§5).
    worktree_header: crate::code::header::WorktreeHeader,
    worktree_header_data: Option<crate::code::header::WorktreeHeaderData>,
    worktree_header_engine: Option<koru_draw::text::TextEngine>,
    pending_header_action: Option<crate::code::header::HeaderAction>,
    /// Right-hand Files explorer pane (Frames 3 & 4).
    files_pane: crate::code::files_pane::FilesPane,
    files_pane_width: f32,
    resizing_files_pane: bool,
    hover_files_divider: bool,
    pending_files_pane_width: Option<f32>,
    pending_files_action: Option<crate::code::files_pane::FilesPaneAction>,
    /// Last pointer position in view coordinates (needed by `scroll_by` and `cursor_icon`).
    pointer: (f32, f32),
}

impl Default for CodeTabChrome {
    fn default() -> Self {
        Self {
            viewport: (0.0, 0.0),
            worktree_header: Default::default(),
            worktree_header_data: None,
            worktree_header_engine: None,
            pending_header_action: None,
            files_pane: Default::default(),
            files_pane_width: crate::code::files_pane::FILES_PANE_WIDTH,
            resizing_files_pane: false,
            hover_files_divider: false,
            pending_files_pane_width: None,
            pending_files_action: None,
            pointer: (0.0, 0.0),
        }
    }
}

/// The few facts a chat tab is drawn from: whether the chat has started, its
/// own title and who answers it. Empty while the chat has not started, which
/// is the face of a new chat — *AI Chat* and the chats glyph.
#[derive(Default)]
struct ChatFace {
    made: bool,
    /// `None` until the chat has a title of its own: not started, or started
    /// and its automatic title not landed yet.
    title: Option<String>,
    provider: String,
}

impl AiChatView {
    /// A pane and a tab share one live session. Move the box, including
    /// composer, attachments and pending commands, without a second Boot.
    pub(crate) fn swap_surface(&mut self, surface: &mut Box<ChatSurface>) {
        std::mem::swap(&mut self.surface, surface);
    }

    pub(crate) fn into_surface(self) -> Box<ChatSurface> {
        self.surface
    }

    fn over(mut surface: Box<ChatSurface>) -> Self {
        surface.offer_mini_apps(koru_features::mini_apps());
        surface.set_hidden_agents(hidden_agents());
        surface.set_agent_defaults(agent_defaults());
        surface.set_agent_order(agent_order());
        surface.set_favorite_models(favorite_models());
        surface.set_agent_accounts(agent_accounts());
        surface.set_link_previews(link_previews());
        // Koru has a Settings tab: the picker's + opens *Agent providers*.
        surface.offer_agent_settings(true);
        // A changed file's path shows the file in Explorer or Finder (D62).
        surface.offer_reveal_paths(koru_workspace_host::reveal::is_supported());
        // The workspace shell dictates into a chat tab's composer: the
        // microphone shows wherever voice is available (D103).
        surface.offer_dictation(koru_dictation::available());
        // And it keeps the Voice preferences: the chevron beside the
        // microphone chooses which one, as Settings does.
        surface.offer_microphone_choice(koru_dictation::available());
        Self::wrapping(surface)
    }

    /// The right-hand pane already supplied the preferences and Bot's
    /// accounts. Preserve them and its live reader when promoting the chat.
    pub(crate) fn wrapping(surface: Box<ChatSurface>) -> Self {
        Self {
            surface,
            diagrams: Default::default(),
            face: ChatFace::default(),
            status: koru_chats_ui::ChatStatus::Idle,
            still: false,
            code: Box::default(),
            origin: None,
        }
    }

    pub fn is_resizing_files_pane(&self) -> bool {
        self.code.resizing_files_pane
    }

    pub fn set_files_pane_width(&mut self, width: f32) -> bool {
        let clamped = width.clamp(
            crate::code::files_pane::FILES_PANE_MIN_WIDTH,
            crate::code::files_pane::FILES_PANE_MAX_WIDTH,
        );
        if (self.code.files_pane_width - clamped).abs() < 0.5 || self.code.resizing_files_pane {
            return false;
        }
        self.code.files_pane_width = clamped;
        let (w, h) = self.code.viewport;
        if w > 0.0 && h > 0.0 {
            self.apply_surface_viewport(w, h);
        }
        true
    }

    pub fn take_files_pane_width(&mut self) -> Option<f32> {
        self.code.pending_files_pane_width.take()
    }

    /// Supply the window's wake proxy so the Files pane's off-thread directory scans wake redraws.
    pub fn set_files_wake(
        &mut self,
        wake: Option<winit::event_loop::EventLoopProxy<koru_workspace_host::app::Wake>>,
    ) {
        self.code.files_pane.set_wake(wake);
    }

    /// Update the worktree/session header shown above this chat tab (§5).
    /// Returns `true` if the header changed.
    pub fn set_worktree_header(
        &mut self,
        data: Option<crate::code::header::WorktreeHeaderData>,
    ) -> bool {
        let folder = data
            .as_ref()
            .filter(|d| !d.folder_path.is_empty())
            .map(|d| std::path::PathBuf::from(&d.folder_path));
        let root_changed = self.code.files_pane.set_root(folder);
        if self.code.worktree_header_data == data {
            return root_changed;
        }
        self.code.worktree_header_data = data;
        self.refresh_face();
        let (w, h) = self.code.viewport;
        if w > 0.0 && h > 0.0 {
            self.apply_surface_viewport(w, h);
        }
        true
    }

    /// Take the latest button click emitted by the worktree header, if any.
    pub fn take_worktree_header_action(&mut self) -> Option<crate::code::header::HeaderAction> {
        self.code.pending_header_action.take()
    }

    /// Take the latest file-open click emitted by the right-hand Files pane, if any.
    pub fn take_files_pane_action(&mut self) -> Option<crate::code::files_pane::FilesPaneAction> {
        self.code.pending_files_action.take()
    }

    pub fn worktree_header_data(&self) -> Option<&crate::code::header::WorktreeHeaderData> {
        self.code.worktree_header_data.as_ref()
    }

    fn header_height(&self) -> f32 {
        self.code
            .worktree_header_data
            .as_ref()
            .map(crate::code::header::WorktreeHeader::total_height)
            .unwrap_or(0.0)
    }

    fn footer_height(&self) -> f32 {
        self.code
            .worktree_header_data
            .as_ref()
            .map(crate::code::header::WorktreeHeader::footer_height)
            .unwrap_or(0.0)
    }

    fn files_pane_width(&self, total_w: f32) -> f32 {
        let open = self
            .code
            .worktree_header_data
            .as_ref()
            .is_some_and(|d| d.files_pane_open);
        if !open || total_w < 460.0 {
            return 0.0;
        }
        let max_w = (total_w - 240.0)
            .max(crate::code::files_pane::FILES_PANE_MIN_WIDTH)
            .min(crate::code::files_pane::FILES_PANE_MAX_WIDTH);
        self.code
            .files_pane_width
            .clamp(crate::code::files_pane::FILES_PANE_MIN_WIDTH, max_w)
            .min((total_w - 240.0).max(0.0))
    }

    fn on_files_divider(&self, x: f32) -> bool {
        let files_w = self.files_pane_width(self.code.viewport.0);
        if files_w <= 0.0 {
            return false;
        }
        let divider_x = self.code.viewport.0 - files_w;
        (x - divider_x).abs() <= crate::code::files_pane::DIVIDER_HIT_HALF_W
    }

    fn apply_surface_viewport(&mut self, w: f32, h: f32) {
        let top = self.header_height();
        let bottom = self.footer_height();
        let right = self.files_pane_width(w);
        self.surface.set_viewport(Rect::new(
            0.0,
            top,
            (w - right).max(0.0),
            (h - top - bottom).max(0.0),
        ));
    }

    /// **Hear this chat's news while its tab is behind another** (D83):
    /// the service's answers, folded in without drawing — a background tab
    /// has to know its reply ended to stop its ring and mark it unread.
    pub fn drain_in_background(&mut self) -> bool {
        self.surface.drain_in_background(std::time::Instant::now())
    }

    /// Accept replies already in transit without scheduling a hidden poll.
    pub(crate) fn drain_queued_updates(&mut self) -> bool {
        self.surface.drain_updates()
    }

    /// When a tab behind another should next hear its news: while a reply
    /// it sent is on its way or running, and never otherwise.
    pub fn background_deadline(&self) -> Option<std::time::Instant> {
        self.surface.background_deadline()
    }

    /// A reply ended, or a question came, since the window last asked.
    pub fn take_arrival(&mut self) -> bool {
        self.surface.take_arrival()
    }

    /// A send was taken or a reply ended since the window last asked: the
    /// chat moves up its list (D85).
    pub fn take_activity(&mut self) -> bool {
        self.surface.take_activity()
    }

    pub fn visible_reply_position(&self, thread: ChatId) -> Option<u64> {
        self.surface.visible_reply_position(thread)
    }

    /// The newest finished message on screen — what a look has seen.
    pub fn newest_seen_message(&self) -> Option<koru_ai_ui::MessageId> {
        self.surface.newest_seen_message()
    }

    pub fn is_working(&self) -> bool {
        self.surface.is_working()
    }

    pub fn needs_you(&self) -> bool {
        self.surface.needs_you()
    }

    /// The surface has read its chat and nothing in it runs or waits
    /// ([`ChatSurface::knows_nothing_runs`]).
    pub fn knows_nothing_runs(&self) -> bool {
        self.surface.knows_nothing_runs()
    }

    /// The chat `chat` read, empty, as the service answers it. Test only.
    #[cfg(test)]
    pub fn pretend_read(&mut self, chat: ChatId) {
        self.surface.pretend_read(chat);
    }

    /// Inform the underlying chat surface whether the hosting window has focus.
    pub fn set_window_focused(&mut self, focused: bool) {
        self.surface.set_window_focused(focused);
    }

    /// Take the status the window's pass decided; `true` when the mark
    /// changed and the strip owes a repaint.
    pub fn set_status(&mut self, status: koru_chats_ui::ChatStatus, reduced_motion: bool) -> bool {
        self.surface.set_reduced_motion(reduced_motion);
        let changed = self.status != status || self.still != reduced_motion;
        self.status = status;
        self.still = reduced_motion;
        changed
    }

    /// Open the chat on what the person has not seen, under a NEW divider,
    /// or put a divider away (`None`) — D84.
    pub fn show_new_from(&mut self, chat: ChatId, after: Option<koru_ai_ui::MessageId>) -> bool {
        self.surface.show_new_from(chat, after)
    }

    pub fn status(&self) -> koru_chats_ui::ChatStatus {
        self.status
    }

    /// The tab's mark, the ring turned to now unless motion is reduced.
    pub fn status_mark(&self) -> Option<koru_shell_chrome::status_mark::StatusMark> {
        self.status
            .mark((!self.still).then(std::time::Instant::now))
    }

    pub fn new() -> Self {
        let mut surface = Box::new(ChatSurface::new_at(
            koru_workspace_host::cli::root_from_args(),
        ));
        // Before the first listing: it is already the window's profile's.
        surface.set_profile(window_profile());
        surface.activate();
        surface.start_new_chat();
        Self::over(surface)
    }

    /// A fresh stand-in chat pre-seeded with a Code project's folder, agent,
    /// model, effort, and title. Nothing is stored in `ai.db` until the person
    /// sends the first message, at which point it is persisted under the
    /// returned [`ChatId`].
    pub fn new_seeded(seed: koru_ai_ui::UnmadeChatSeed) -> (Self, ChatId) {
        let mut surface = Box::new(ChatSurface::new_at(
            koru_workspace_host::cli::root_from_args(),
        ));
        surface.set_profile(window_profile());
        surface.activate();
        let id = surface.start_new_chat_seeded(seed);
        (Self::over(surface), id)
    }

    /// Take the chat's face again if it moved — started, renamed, given its
    /// automatic title, reseated onto another chat. `true` when it did, and
    /// the tab's label is owed a refresh. Two string comparisons otherwise.
    pub fn refresh_face(&mut self) -> bool {
        let made = self.surface.current_chat_made();
        let seeded_code = !made && self.code.worktree_header_data.is_some();
        let (title, provider) = if made || seeded_code {
            (
                self.surface.current_chat_own_title(),
                self.surface.current_chat_provider().unwrap_or_default(),
            )
        } else {
            (None, "")
        };
        if made == self.face.made
            && title == self.face.title.as_deref()
            && provider == self.face.provider
        {
            return false;
        }
        self.face = ChatFace {
            made,
            title: title.map(str::to_owned),
            provider: provider.to_owned(),
        };
        true
    }

    /// The chat's full title once it has started and has one of its own;
    /// `None` before. The tab's label is this cut short; a screen reader is
    /// given all of it.
    pub fn started_title(&self) -> Option<&str> {
        self.face.title.as_deref()
    }

    /// The mark the tab wears once the chat has started: its agent's brand
    /// (Claude, Codex, …) through the one mapping the model picker draws
    /// with. `None` before the chat starts and for Koru's own providers,
    /// which keep the chats glyph.
    pub fn mark(&self) -> Option<koru_draw::brand::ProfileMark> {
        (self.face.made || self.code.worktree_header_data.is_some())
            .then(|| koru_ai_ui::provider_mark(&self.face.provider))
            .flatten()
    }

    pub fn chat_id(&self) -> Option<ChatId> {
        self.surface.current_chat_id()
    }

    /// The chat id shown on screen, including an unmade stand-in chat not yet
    /// persisted to SQLite (used to attach Code's worktree header and Files
    /// pane before the first message is sent).
    pub fn shown_chat_id(&self) -> Option<ChatId> {
        self.surface.shown_chat_id()
    }

    /// Where the chat is scrolled to — what the window's history records
    /// when the person leaves this tab (D102).
    pub fn conversation_scroll(&self) -> f32 {
        self.surface.conversation_scroll()
    }

    /// Put a chat this tab was just opened on back where history left it,
    /// once its read lands, rather than at its end.
    pub fn restore_conversation_scroll(&mut self, scroll: f32) {
        self.surface.restore_conversation_scroll(scroll);
    }

    /// A reply running in this tab's chat, as a send the service took
    /// leaves it.
    #[cfg(test)]
    pub fn pretend_reply_running(&mut self) {
        self.surface.pretend_reply_running();
    }

    /// Recent chats this surface has listed, most recent first. Empty until
    /// it has booted.
    pub fn recent_chats(&self, limit: usize) -> Vec<(ChatId, String)> {
        self.surface.recent_chats(limit)
    }

    /// A chat tab opened on its provider setup — where Settings' *Open Koru
    /// AI setup…* landed, as a tab of its own rather than the side panel.
    ///
    /// Dormant: nothing opens the setup for now (`ChatSurface::open_setup`).
    #[allow(dead_code)]
    pub fn setup() -> Self {
        let mut view = Self::new();
        view.surface.open_setup();
        view
    }

    /// A fresh chat that starts with `document` as a chip in the composer,
    /// as `@` would put it there: the page's `…` → *Open in chat*. The chip
    /// pins the document when the message is sent.
    pub fn on_document(document: DocumentId, title: String) -> Self {
        let mut view = Self::new();
        view.surface.attach_document(document, title);
        view
    }

    /// **A fresh chat about one paragraph of a page** (`/chat`): the page a
    /// chip in the composer as [`Self::on_document`] puts it, the paragraph
    /// quoted under it, and where it came from remembered so the paragraph
    /// can be linked to the chat once a message has been accepted. The quote
    /// goes in second: attaching the page sets the whole message. An empty
    /// paragraph attaches the page alone.
    pub fn about_passage(
        document: DocumentId,
        title: String,
        passage: &str,
        origin: PassageOrigin,
    ) -> Self {
        let mut view = Self::on_document(document, title);
        view.surface.insert_quote(passage);
        view.origin = Some(Box::new(HeldOrigin { origin, chat: None }));
        view
    }

    /// Whether this chat still owes the paragraph it was started from a link.
    #[cfg(test)]
    pub fn holds_origin(&self) -> bool {
        self.origin.is_some()
    }

    /// **The link this chat owes its paragraph, once**: the origin and the
    /// accepted first message, the moment the service accepts it.
    ///
    /// The origin belongs to the one chat this tab opened for. If the tab is
    /// switched to another chat before anything was sent, that chat is gone
    /// and the origin goes with it: nothing sent later from this tab is about
    /// that paragraph. Closing the tab drops it with the view. Cheap when
    /// there is no origin, which is every other chat tab.
    pub fn take_origin_link(&mut self) -> Option<(PassageOrigin, koru_ai_ui::FirstTurn)> {
        self.origin.as_ref()?;
        let shown = self.surface.shown_chat_id();
        let surface = &mut self.surface;
        origin_link(&mut self.origin, shown, || {
            surface.take_first_turn_accepted()
        })
    }

    /// This tab's chat surface, for the container routing a dictation into
    /// its composer and showing the recording there (D103).
    pub fn dictation_surface(&self) -> &ChatSurface {
        &self.surface
    }

    pub fn dictation_surface_mut(&mut self) -> &mut ChatSurface {
        &mut self.surface
    }

    /// Send `text` to this tab's Bot as the person's message
    /// ([`ChatSurface::send_to_bot`]).
    pub fn send_to_bot(&mut self, text: &str) -> bool {
        self.surface.send_to_bot(text)
    }

    /// What is typed or attached here and has not been sent: the text, which
    /// is empty when there are only attachments. `None` when nothing is.
    pub fn unsent(&mut self) -> Option<String> {
        self.surface
            .has_unsent_draft()
            .then(|| self.surface.dictation_composer().text())
    }

    /// The message in the composer, chips in their `[[koru://doc/…]]`
    /// spelling.
    #[cfg(test)]
    pub fn composer_text(&mut self) -> String {
        self.surface.dictation_composer().text()
    }

    #[cfg(test)]
    pub fn setup_open(&self) -> bool {
        self.surface.setup_open()
    }

    /// **Open the model picker for the chat shown** (a Bot's *Switch
    /// model…*, 2026-12-01). `false` until the chat is read.
    pub fn open_model_choice(&mut self) -> bool {
        self.surface.open_model_choice()
    }

    /// Move this tab's chat to `block` — a chat link or a search hit naming a
    /// chat this tab already shows. The block is highlighted where it is.
    pub fn open_link(&mut self, chat: ChatId, block: Option<koru_ai_ui::MessageBlockId>) -> bool {
        self.surface.open_link(chat, block)
    }

    /// Open an existing chat in this tab instead of starting a fresh one,
    /// at `block` when there is one — a chat link or a search hit.
    pub fn existing(id: ChatId, block: Option<koru_ai_ui::MessageBlockId>) -> Self {
        let mut surface = Box::new(ChatSurface::new_at(
            koru_workspace_host::cli::root_from_args(),
        ));
        surface.set_profile(window_profile());
        surface.activate();
        surface.open_link(id, block);
        Self::over(surface)
    }

    /// **The chat a Bot tab embeds** (Bots P1.8 S4): an owned surface
    /// (`ChatSurface::new_owned_at`) bound to the Bot's conversation, so its
    /// turns carry the Bot's destination and a conversation that cannot be
    /// read never becomes an ordinary chat. **Not activated**: the Bot tab
    /// starts it the first time it is shown, so a Bot tab restored behind
    /// another dials nothing.
    pub fn owned(conversation: koru_ai_ui::OwnedConversation) -> Self {
        let mut surface = Box::new(ChatSurface::new_owned_at(
            koru_workspace_host::cli::root_from_args(),
        ));
        surface.set_profile(window_profile());
        surface.bind_owned(conversation);
        Self::over(surface)
    }

    /// Start the surface's reader, once. `true` the first time.
    pub fn activate(&mut self) -> bool {
        self.surface.activate()
    }

    /// Stop the surface's client while keeping its draft and staged
    /// attachments ([`ChatSurface::deactivate`]): a Bot in Trash reads
    /// nothing, and its unsent words are there again on Restore.
    pub fn deactivate(&mut self) -> bool {
        self.surface.close_bot_work();
        self.surface.deactivate()
    }

    /// Bind the owned surface to `conversation` again — the Bot's newer
    /// answer, or a retry after it was unavailable.
    pub fn bind_owned(&mut self, conversation: koru_ai_ui::OwnedConversation) -> bool {
        self.surface.bind_owned(conversation)
    }

    /// The conversation the owned surface is bound to.
    pub fn owned_conversation(&self) -> Option<&koru_ai_ui::OwnedConversation> {
        self.surface.owned()
    }

    // ---- A host-drawn empty transcript (`koru_ai_ui::owned`): a Bot tab
    // draws its Bot's quick setup where an empty chat's greeting would be.

    /// The host draws the empty transcript, or no longer does.
    pub fn host_empty_transcript(&mut self, hosted: bool) -> bool {
        self.surface.host_empty_transcript(hosted)
    }

    /// Whether the conversation shown is read and empty; `None` until read.
    pub fn transcript_is_empty(&self) -> Option<bool> {
        self.surface.transcript_is_empty()
    }

    /// The room the host draws in, while its content is what shows.
    pub fn hosted_empty_area(&mut self) -> Option<Rect> {
        self.surface.hosted_empty_area()
    }

    /// A press in the host's room that nothing of the chat's claimed.
    pub fn take_hosted_press(&mut self) -> Option<(f32, f32)> {
        self.surface.take_hosted_press()
    }

    /// The host's own content holds the keyboard, or gave it back.
    pub fn set_host_keyboard(&mut self, held: bool) -> bool {
        self.surface.set_host_keyboard(held)
    }

    /// [`View::draw`], with the host's painter for the empty transcript.
    pub fn draw_hosting(
        &mut self,
        scene: &mut Scene,
        workspace: &Workspace,
        root: Affine,
        paint: koru_ai_ui::EmptyTranscriptPaint<'_>,
        caret_on: bool,
    ) {
        self.before_draw(workspace);
        self.surface.draw_hosting(scene, root, paint, caret_on);
    }

    /// What every draw tells the surface first: the window's workspace, no
    /// document of its own, and whether the Store holds what it owes.
    fn before_draw(&mut self, workspace: &Workspace) {
        let workspace_id = workspace
            .current()
            .map(|id| koru_store_core::ids::WorkspaceId::from_uuid(id.as_uuid()));
        self.surface.set_context_workspace(workspace_id);
        self.surface.set_context_document(None);
        self.surface
            .submit_embedded_when_durable(workspace.owed() == 0);
    }

    /// Lay the chat out in `area` of its host's view — a Bot tab puts it
    /// below its header. Input and drawing keep the host's coordinates: the
    /// surface hit-tests and paints inside its viewport wherever it sits.
    pub fn set_area(&mut self, area: Rect) -> bool {
        self.surface.set_viewport(area)
    }

    /// **The window's profile** (AI schema 13): the chats this tab lists, the
    /// profile a chat it starts is made in, and the only profile whose chat
    /// it shows.
    pub fn set_profile(&mut self, profile: Option<koru_ai_ui::ProfileId>) -> bool {
        self.surface.set_profile(profile)
    }

    /// A chat of another profile this tab was asked to show, taken once:
    /// the window hands it to the Agent for a window of that profile.
    pub fn take_wants_open_elsewhere(&mut self) -> Option<koru_ai_ui::ChatElsewhere> {
        self.surface.take_wants_open_elsewhere()
    }

    /// Whether this tab's chat surface changed the chat list since the last
    /// ask — a chat made, renamed, deleted or answered. The window's Chats
    /// view refreshes on it (AGENTUX I5).
    pub fn take_chat_list_changed(&mut self) -> bool {
        self.surface.take_chat_list_changed()
    }

    /// Rename a chat through this tab's surface — the Chats view's rename,
    /// sent here when this tab shows the chat so its label follows.
    pub fn rename_chat(&mut self, chat: ChatId, title: &str) -> bool {
        self.surface.rename_chat(chat, title)
    }

    /// The last rename the service refused, and its code, taken once
    /// ([`ChatSurface::take_rename_refused`]).
    pub fn take_rename_refused(&mut self) -> Option<(ChatId, String)> {
        self.surface.take_rename_refused()
    }

    /// The service refused a rename with `code`, as the surface's reader
    /// hands it on.
    #[cfg(test)]
    pub fn pretend_rename_refused(&mut self, chat: ChatId, code: &str) {
        self.surface
            .pretend_rename_refused(chat, code, "developer text, never shown");
    }

    /// Pin or unpin a chat through this tab's surface — the Chats view's
    /// pin, sent here when this tab shows the chat (D86).
    pub fn pin_chat(&mut self, chat: ChatId, pinned: bool) -> bool {
        self.surface.pin_chat(chat, pinned)
    }

    /// `Ctrl+Shift+↑`/`↓` in this tab: the container moves to the chat
    /// above or below in its Chats list (D87).
    pub fn take_wants_chat_step(&mut self) -> Option<koru_chats_ui::ChatStep> {
        self.surface.take_wants_chat_step()
    }
    pub fn take_mini_app_creation(&mut self) -> Option<koru_ai_ui::MiniAppCreation> {
        self.surface.take_mini_app_creation()
    }
    pub fn mini_app_renderer_id(&self) -> uuid::Uuid {
        self.surface.mini_app_renderer_id()
    }
    pub fn offer_mini_apps(&mut self, visible: bool) {
        self.surface
            .offer_mini_apps(koru_features::mini_apps() && visible);
    }
    pub fn mini_app_opened(&mut self, request: uuid::Uuid, opened: bool) {
        self.surface.mini_app_opened(request, opened);
    }

    /// The chats this tab's surface last listed.
    pub fn listed_chats(&self) -> &[koru_chats_ui::Chat] {
        self.surface.listed_chats()
    }

    pub fn set_recent_documents(&mut self, documents: Vec<(DocumentId, String)>) -> bool {
        self.surface.set_recent_documents(documents)
    }

    /// **The choices a host adds to the composer's `@` picker**, above the
    /// pages (`ChatSurface::set_mention_choices`). Only a Bot's tab feeds
    /// one, with the Bots its Bot may ask (`bots::mentions`); an ordinary
    /// chat tab is never fed and lists pages only.
    pub fn set_mention_choices(&mut self, section: &koru_ai_ui::ExtraSection) -> bool {
        self.surface.set_mention_choices(section)
    }

    /// The choices last fed: empty for a chat nobody feeds. Test only.
    #[cfg(test)]
    pub fn mention_choices(&self) -> &koru_ai_ui::ExtraSection {
        self.surface.mention_choices()
    }

    /// Whether the composer's `@` picker is open.
    pub fn mention_picker_open(&self) -> bool {
        self.surface.mention_picker_open()
    }

    /// The names mentioned Bots are known by now, for the sent messages.
    pub fn set_mention_names(
        &mut self,
        names: &std::collections::HashMap<uuid::Uuid, String>,
    ) -> bool {
        self.surface.set_mention_names(names)
    }

    pub fn take_openai_credential_request(&mut self) -> Option<OpenAiCredentialRequest> {
        self.surface.take_openai_credential_request()
    }

    pub fn openai_credential_saved(&mut self, result: Result<(), String>) -> bool {
        self.surface.openai_credential_saved(result)
    }

    pub fn take_working_folder_request(&mut self) -> Option<WorkingFolderRequest> {
        self.surface.take_working_folder_request()
    }

    pub fn working_folder_chosen(&mut self, chat: ChatId, folder: std::path::PathBuf) -> bool {
        self.surface.working_folder_chosen(chat, folder)
    }

    pub fn computer_path_chosen(
        &mut self,
        kind: koru_ai_ui::ComputerPickerKind,
        path: std::path::PathBuf,
    ) -> bool {
        self.surface.computer_path_chosen(kind, path)
    }

    pub fn workspace_file_imported(
        &mut self,
        op: uuid::Uuid,
        result: Result<koru_ai_ui::DocumentId, String>,
    ) -> bool {
        self.surface.workspace_file_imported(op, result)
    }

    /// Whether the Bot changed its Routines in this conversation, taken once.
    pub fn take_routines_changed(&mut self) -> bool {
        self.surface.take_routines_changed()
    }

    /// The documents whose previews this chat wants, taken once.
    pub fn take_document_preview_requests(&mut self) -> Vec<koru_ai_ui::DocumentPreviewRequest> {
        self.surface.take_document_preview_requests()
    }

    /// A document's preview, drawn by the window.
    pub fn set_document_preview(
        &mut self,
        document: koru_ai_core::DocumentId,
        revision: u64,
        preview: Option<koru_ai_ui::DocumentPreview>,
    ) -> bool {
        self.surface
            .set_document_preview(document, revision, preview)
    }

    /// Hand a forwarded message to this chat's bar.
    pub fn forward_here(&mut self, chat: Option<koru_ai_ui::ChatId>, markdown: String) {
        self.surface.forward_here(chat, markdown);
    }

    /// The Bot a row of this conversation asked to open as itself.
    pub(crate) fn take_open_bot(&mut self) -> Option<(koru_ai_core::bots::BotId, String)> {
        self.surface.take_open_bot()
    }

    pub(crate) fn take_open_bot_conversation(
        &mut self,
    ) -> Option<(koru_ai_core::bots::BotId, String, koru_ai_core::ChatId)> {
        self.surface.take_open_bot_conversation()
    }

    #[cfg(all(windows, feature = "cloud-bot-preview"))]
    pub(crate) fn bot_connection_changed(&mut self, bot: koru_ai_core::bots::BotId) {
        self.surface.bot_connection_changed(bot);
    }

    pub(crate) fn managed_tab_title(&self) -> Option<koru_ai_ui::ManagedTabTitle> {
        self.surface.managed_tab_title()
    }

    pub(crate) fn queued_position(&self) -> Option<u32> {
        self.surface.queued_position()
    }

    pub(crate) fn take_memory_trash_action(&mut self) -> Option<koru_ai_ui::MemoryTrashAction> {
        self.surface.take_memory_trash_action()
    }

    pub(crate) fn retry_memory_in_trash(&mut self) -> bool {
        self.surface.retry_memory_in_trash()
    }

    pub(crate) fn set_bot_faces(
        &mut self,
        faces: std::collections::HashMap<uuid::Uuid, u8>,
    ) -> bool {
        self.surface.set_bot_faces(faces)
    }

    pub(crate) fn set_working_bot(
        &mut self,
        face: u8,
        name: &str,
        pose: koru_draw::face::FacePose,
    ) -> bool {
        self.surface.set_working_bot(face, name, pose)
    }

    /// The coding agents turned off on this machine (Agent providers).
    pub fn set_hidden_agents(&mut self, keys: Vec<String>) -> bool {
        self.surface.set_hidden_agents(keys)
    }

    /// Where a new chat starts (Agent providers).
    pub fn set_agent_defaults(&mut self, defaults: koru_ai_ui::AgentDefaults) -> bool {
        self.surface.set_agent_defaults(defaults)
    }

    /// The order the agents are listed in (Agent providers).
    pub fn set_agent_order(&mut self, keys: Vec<String>) -> bool {
        self.surface.set_agent_order(keys)
    }

    /// Each agent's accounts, for the picker (agent-accounts).
    pub fn set_agent_accounts(&mut self, accounts: Vec<koru_ai_ui::AgentAccountsView>) -> bool {
        self.surface.set_agent_accounts(accounts)
    }

    /// The holder’s account, from the same snapshot shown by the picker.
    pub(crate) fn active_account_label(
        &self,
        provider: &koru_ai_core::AiProviderId,
    ) -> Option<String> {
        self.surface.active_account_label(provider)
    }

    /// Re-read cached agent readiness from the service (e.g. after a managed
    /// provider re-probe finishes).
    pub fn refresh_agent_status(&mut self) {
        self.surface.refresh_agent_status();
    }

    /// An account chosen or *Add account…* pressed in the picker.
    pub fn take_account_request(&mut self) -> Option<koru_ai_ui::AccountRequest> {
        self.surface.take_account_request()
    }

    pub fn set_allowance_banner(
        &mut self,
        banner: Option<koru_ai_ui::AllowanceBannerView>,
    ) -> bool {
        self.surface.set_allowance_banner(banner)
    }

    pub fn take_allowance_banner_action(&mut self) -> Option<koru_ai_ui::AllowanceBannerAction> {
        self.surface.take_allowance_banner_action()
    }

    /// The `(agent_kind, account_id)` currently displayed in the open picker.
    pub fn model_picker_shown_account(&self) -> Option<(String, Option<String>)> {
        self.surface.model_picker_shown_account()
    }

    /// A right-click while this chat's picture viewer is up. `false` when
    /// it is not.
    pub fn viewer_context_menu(&mut self, x: f32, y: f32) -> bool {
        self.surface.viewer_context_menu(x, y)
    }

    /// A right-click anywhere on this chat: its composer popovers (microphone
    /// settings, approval modes) or response-selection menu.
    pub fn context_menu(&mut self, x: f32, y: f32) -> bool {
        self.surface.context_menu(x, y)
    }

    /// The models starred in the picker (D46), as the roaming setting holds
    /// them.
    pub fn set_favorite_models(&mut self, favorites: Vec<koru_ai_ui::FavoriteModel>) -> bool {
        self.surface.set_favorite_models(favorites)
    }

    /// *Link previews* in this chat's replies (Settings, Editor). `true`
    /// when it moved, and the chat is owed a redraw.
    pub fn set_link_previews(&mut self, on: bool) -> bool {
        self.surface.set_link_previews(on)
    }

    /// A star was pressed in this chat's picker: the whole list to store.
    pub fn take_favorite_models_request(&mut self) -> Option<Vec<koru_ai_ui::FavoriteModel>> {
        self.surface.take_favorite_models_request()
    }
}

/// **The agents turned off on this machine, for chat tabs opened later.**
/// **The profile this process's windows are in** (AI schema 13), for chat
/// tabs made later — the arrangement [`HIDDEN_AGENTS`] has. One per process,
/// because a Koru process holds one profile: a switch moves every window of
/// it, and the window pushes the new one to every surface it holds.
static WINDOW_PROFILE: std::sync::Mutex<Option<koru_ai_ui::ProfileId>> =
    std::sync::Mutex::new(None);

pub(crate) fn set_window_profile(profile: Option<koru_ai_ui::ProfileId>) {
    *WINDOW_PROFILE
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = profile;
}

fn window_profile() -> Option<koru_ai_ui::ProfileId> {
    *WINDOW_PROFILE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

/// The window pushes the list to every surface it holds when it changes;
/// a tab made afterwards takes it from here. One list per process, because
/// the setting is one per machine.
static HIDDEN_AGENTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn set_hidden_agents(keys: Vec<String>) {
    *HIDDEN_AGENTS
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = keys;
}

pub(crate) fn hidden_agents() -> Vec<String> {
    HIDDEN_AGENTS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

/// **Where a new chat starts, for chat tabs opened later** — the same
/// arrangement as [`HIDDEN_AGENTS`], for the same reason.
static AGENT_DEFAULTS: std::sync::Mutex<Option<koru_ai_ui::AgentDefaults>> =
    std::sync::Mutex::new(None);

pub(crate) fn set_agent_defaults(defaults: koru_ai_ui::AgentDefaults) {
    *AGENT_DEFAULTS
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = Some(defaults);
}

pub(crate) fn agent_defaults() -> koru_ai_ui::AgentDefaults {
    AGENT_DEFAULTS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
        .unwrap_or_default()
}

/// **The agents' order, for chat tabs opened later** — the same
/// arrangement again.
static AGENT_ORDER: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn set_agent_order(keys: Vec<String>) {
    *AGENT_ORDER
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = keys;
}

pub(crate) fn agent_order() -> Vec<String> {
    AGENT_ORDER
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

/// **The picker's favorites, for chat tabs opened later** — the same
/// arrangement again; one list per process, because the setting is one per
/// person.
static FAVORITE_MODELS: std::sync::Mutex<Vec<koru_ai_ui::FavoriteModel>> =
    std::sync::Mutex::new(Vec::new());

pub(crate) fn set_favorite_models(favorites: Vec<koru_ai_ui::FavoriteModel>) {
    *FAVORITE_MODELS
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = favorites;
}

pub(crate) fn favorite_models() -> Vec<koru_ai_ui::FavoriteModel> {
    FAVORITE_MODELS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

/// **Each agent's accounts, for chat tabs opened later** (agent-accounts).
static AGENT_ACCOUNTS: std::sync::Mutex<Vec<koru_ai_ui::AgentAccountsView>> =
    std::sync::Mutex::new(Vec::new());

pub(crate) fn set_agent_accounts(accounts: Vec<koru_ai_ui::AgentAccountsView>) {
    *AGENT_ACCOUNTS
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = accounts;
}

fn agent_accounts() -> Vec<koru_ai_ui::AgentAccountsView> {
    AGENT_ACCOUNTS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
}

/// **Link previews, for chat tabs opened later** — the same arrangement
/// again; one value per process, because the setting is one per person. On
/// until the window's preferences say otherwise, as the setting's default is.
static LINK_PREVIEWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub(crate) fn set_link_previews(on: bool) {
    LINK_PREVIEWS.store(on, std::sync::atomic::Ordering::Relaxed);
}

fn link_previews() -> bool {
    LINK_PREVIEWS.load(std::sync::atomic::Ordering::Relaxed)
}

impl AiChatView {
    /// Whether a picture is open in the chat's viewer, which the container
    /// lifts to the whole window like a document's diagram viewer.
    pub fn viewer_open(&self) -> bool {
        self.surface.viewer_open()
    }

    pub fn set_viewer_lift(&mut self, lift: Option<koru_ai_ui::ViewerLift>) {
        self.surface.set_viewer_lift(lift);
    }

    pub fn draw_lifted_viewer(&mut self, scene: &mut Scene, root: Affine) {
        self.surface.draw_lifted_viewer(scene, root);
    }

    pub fn viewer_semantics(
        &self,
        lang: koru_i18n::Lang,
    ) -> Option<koru_ui::media_viewer::ViewerSemantics> {
        self.surface.viewer_semantics(lang)
    }

    pub fn viewer_act(&mut self, action: koru_ui::media_viewer::Action) -> bool {
        self.surface.viewer_act(action)
    }

    pub fn viewer_zoom_key(&mut self, key: koru_ui::media_viewer::ZoomKey) -> bool {
        self.surface.viewer_zoom_key(key)
    }

    pub fn viewer_zoom_wheel(&mut self, delta: MouseScrollDelta, x: f32, y: f32) -> bool {
        self.surface.viewer_zoom_wheel(delta, x, y)
    }
}

impl View for AiChatView {
    fn take_wants_copy_diagram(&mut self) -> Option<koru_workspace_host::CopyDiagram> {
        self.surface
            .take_diagram_copy()
            .map(|prepared| koru_workspace_host::CopyDiagram { prepared })
    }

    fn take_wants_save_diagram_as(
        &mut self,
        _ws: &WorkspaceDoc,
    ) -> Option<koru_workspace_host::SaveDiagram> {
        self.surface
            .take_diagram_save()
            .map(|prepared| koru_workspace_host::SaveDiagram {
                title: prepared.scene().acc_title.clone().unwrap_or_default(),
                prepared,
            })
    }

    fn set_mods(&mut self, mods: ModifiersState) {
        self.surface.set_mods(mods);
    }

    fn key(
        &mut self,
        _ws: &mut WorkspaceDoc,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if self.files_pane_width(self.code.viewport.0) > 0.0 && self.code.files_pane.is_focused() {
            let code = &mut *self.code;
            let engine = code
                .worktree_header_engine
                .get_or_insert_with(koru_draw::text::TextEngine::new);
            let (handled, action) = code.files_pane.key(engine, key, text, mods);
            if let Some(act) = action {
                code.pending_files_action = Some(act);
            }
            if handled {
                return true;
            }
        }
        self.surface.key(key, text, mods)
    }

    fn mouse_down(&mut self, _ws: &mut WorkspaceDoc, x: f32, y: f32, _ctrl: bool) -> bool {
        self.code.pointer = (x, y);
        if self.on_files_divider(x) {
            self.code.resizing_files_pane = true;
            self.code.hover_files_divider = true;
            return true;
        }
        let files_w = self.files_pane_width(self.code.viewport.0);
        let main_w = (self.code.viewport.0 - files_w).max(0.0);
        if files_w > 0.0 && x >= main_w {
            let code = &mut *self.code;
            let engine = code
                .worktree_header_engine
                .get_or_insert_with(koru_draw::text::TextEngine::new);
            let (handled, action) = code.files_pane.pointer_press(engine, x, y);
            if let Some(act) = action {
                code.pending_files_action = Some(act);
            }
            return handled;
        }
        let code = &mut *self.code;
        code.files_pane.blur();
        if let Some(data) = &code.worktree_header_data {
            let h = crate::code::header::WorktreeHeader::total_height(data);
            if x < main_w {
                if let Some(action) = code.worktree_header.pointer_press(x, y, data) {
                    code.pending_header_action = Some(action);
                    return true;
                }
                if y < h {
                    return true;
                }
            }
        }
        self.surface.mouse_down(x, y)
    }

    fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.code.pointer = (x, y);
        if self.code.resizing_files_pane {
            let (w, h) = self.code.viewport;
            let max_w = (w - 240.0)
                .max(crate::code::files_pane::FILES_PANE_MIN_WIDTH)
                .min(crate::code::files_pane::FILES_PANE_MAX_WIDTH);
            let next = (w - x).clamp(crate::code::files_pane::FILES_PANE_MIN_WIDTH, max_w);
            if (next - self.code.files_pane_width).abs() >= 0.5 {
                self.code.files_pane_width = next;
                self.apply_surface_viewport(w, h);
                return true;
            }
            return false;
        }
        let on_div = self.on_files_divider(x);
        let mut changed = on_div != self.code.hover_files_divider;
        self.code.hover_files_divider = on_div;
        if self.code.worktree_header_data.is_some() {
            changed |= self.code.worktree_header.pointer_move(x, y);
        }
        if self.files_pane_width(self.code.viewport.0) > 0.0 {
            changed |= self.code.files_pane.pointer_move(x, y);
        }
        self.surface.mouse_move(x, y) || changed
    }

    fn mouse_up(&mut self, _ws: &mut WorkspaceDoc) -> bool {
        if self.code.resizing_files_pane {
            self.code.resizing_files_pane = false;
            self.code.pending_files_pane_width = Some(self.code.files_pane_width);
            return true;
        }
        self.surface.mouse_up()
    }

    fn mouse_double_click(&mut self, _ws: &WorkspaceDoc, x: f32, y: f32) -> bool {
        let files_w = self.files_pane_width(self.code.viewport.0);
        if files_w > 0.0 && x >= self.code.viewport.0 - files_w {
            if let Some(action) = self.code.files_pane.pointer_double_click(x, y) {
                self.code.pending_files_action = Some(action);
                return true;
            }
            return false;
        }
        self.surface.mouse_double_click(x, y)
    }

    fn scroll_by(&mut self, delta: MouseScrollDelta) {
        let files_w = self.files_pane_width(self.code.viewport.0);
        let pointer = self.code.pointer;
        if files_w > 0.0 && self.code.files_pane.contains(pointer.0, pointer.1) {
            self.code.files_pane.scroll_by(delta);
            return;
        }
        self.surface.scroll_by(delta);
    }

    fn set_viewport(&mut self, w: f32, h: f32) {
        self.code.viewport = (w, h);
        self.apply_surface_viewport(w, h);
    }

    fn cursor_icon(&self) -> CursorIcon {
        if self.code.resizing_files_pane || self.code.hover_files_divider {
            return CursorIcon::ColResize;
        }
        let files_w = self.files_pane_width(self.code.viewport.0);
        let pointer = self.code.pointer;
        if files_w > 0.0 && self.code.files_pane.contains(pointer.0, pointer.1) {
            return self.code.files_pane.cursor_icon();
        }
        if self.code.worktree_header_data.is_some() && self.code.worktree_header.is_hovered() {
            return self.code.worktree_header.cursor_icon();
        }
        self.surface.cursor_icon()
    }

    fn adopt(&mut self, _ws: &WorkspaceDoc) {}

    fn reseat(&mut self, _ws: &WorkspaceDoc) {}

    fn invalidate(&mut self) {
        self.surface.invalidate();
    }

    fn draw(
        &mut self,
        scene: &mut Scene,
        workspace: &Workspace,
        _images: &koru_draw::ImageCache,
        root: Affine,
        caret_on: bool,
        _pointer: (f32, f32),
    ) {
        self.before_draw(workspace);
        let viewport = self.code.viewport;
        let files_w = self.files_pane_width(viewport.0);
        let main_w = (viewport.0 - files_w).max(0.0);
        if let Some(data) = self.code.worktree_header_data.clone() {
            let h = crate::code::header::WorktreeHeader::total_height(&data);
            if h > 0.0 {
                let code = &mut *self.code;
                let engine = code
                    .worktree_header_engine
                    .get_or_insert_with(koru_draw::text::TextEngine::new);
                code.worktree_header.draw(
                    scene,
                    root,
                    engine,
                    Rect::new(0.0, 0.0, main_w, h),
                    &data,
                );
            }
        }
        self.surface.draw_with_caret_phase(scene, root, caret_on);
        if let Some(data) = self.code.worktree_header_data.clone() {
            let fh = crate::code::header::WorktreeHeader::footer_height(&data);
            if fh > 0.0 && viewport.1 >= fh {
                let composer = self.surface.composer_box();
                let (footer_rect, aligned) = if composer.h > 0.0 && composer.w > 0.0 {
                    let fy = (composer.y + composer.h + 4.0).min((viewport.1 - fh).max(0.0));
                    (Rect::new(composer.x, fy, composer.w, fh), true)
                } else {
                    (Rect::new(0.0, viewport.1 - fh, main_w, fh), false)
                };
                let code = &mut *self.code;
                let engine = code
                    .worktree_header_engine
                    .get_or_insert_with(koru_draw::text::TextEngine::new);
                code.worktree_header.draw_composer_footer(
                    scene,
                    root,
                    engine,
                    footer_rect,
                    aligned,
                    &data,
                );
            }
        }
        if files_w > 0.0 {
            let code = &mut *self.code;
            let engine = code
                .worktree_header_engine
                .get_or_insert_with(koru_draw::text::TextEngine::new);
            code.files_pane.draw(
                scene,
                root,
                engine,
                Rect::new(main_w, 0.0, files_w, viewport.1),
                caret_on,
            );
            if code.resizing_files_pane || code.hover_files_divider {
                let p = koru_draw::theme::p();
                let color = if code.resizing_files_pane {
                    p.accent
                } else {
                    p.accent.multiply_alpha(0.5)
                };
                koru_draw::scene::fill(
                    scene,
                    root,
                    color,
                    &koru_draw::scene::rect(main_w - 0.5, 0.0, 2.0, viewport.1),
                );
            }
        }
    }

    fn animating(&self) -> bool {
        self.surface.animating()
    }

    fn maintenance_deadline(&self) -> Option<std::time::Instant> {
        self.surface.maintenance_deadline()
    }

    fn maintenance_clock(&self) -> Option<(std::time::Instant, &'static str)> {
        self.surface.maintenance_clock()
    }

    fn maintain(&mut self, _ws: &mut WorkspaceDoc, now: std::time::Instant) -> bool {
        let mut changed = self.surface.maintain(now);
        changed |= self.diagrams.maintain(&mut self.surface);
        changed |= self.code.files_pane.poll();
        changed
    }
}

#[cfg(test)]
mod tests;
