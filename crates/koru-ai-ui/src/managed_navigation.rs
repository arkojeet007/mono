// SPDX-License-Identifier: MPL-2.0
//! Engine navigation composed from the shared element action card. Data is
//! fetched on the reader; this module performs no I/O and starts no timer.
use super::*;
use koru_ai_wire::bot_threads as wire;
use koru_i18n::{Key as Words, t};
use questions::input::Actions;
use uuid::Uuid;
mod chip;
mod exchange;
mod handoff;
mod reply;
mod reply_context;
mod room;
use room::{speaker, suggestion};
mod routine;
mod tile;
pub(crate) mod timeline;
mod turn;

static THREAD_STATES: koru_draw::el::StateRecipe = koru_draw::el::StateRecipe {
    name: "Bot thread link",
    base: koru_draw::el::Look::NONE,
    selected: koru_draw::el::Look::NONE,
    hover: koru_draw::el::Look::NONE,
    pressed: koru_draw::el::Look::NONE,
    selected_hover: koru_draw::el::Look::NONE,
    selected_pressed: koru_draw::el::Look::NONE,
    disabled: koru_draw::el::Look::NONE,
    focus: Some(koru_draw::el::Ring::Line(koru_draw::theme::Line::Focus)),
};

#[derive(Default)]
pub(crate) struct Page {
    pub references: timeline::Batch,
    pub after: Option<Uuid>,
    pub items: Vec<wire::Card>,
    pub next: Option<Uuid>,
}
#[derive(Default)]
pub(crate) struct State {
    origin_revision: u64,
    references: timeline::Batch,
    reference_scan: timeline::Batch,
    items: Vec<wire::Card>,
    scan: Vec<wire::Card>,
    pub next: Option<Uuid>,
    // Later scans keep the last complete projection visible, even when
    // that projection was empty. Only the first scan can block opening.
    pub opening: bool,
    rows: Vec<Row>,
    /// Expanded consecutive quiet timeline groups, keyed by a member card's
    /// id and holding the current visible row limit and active kind filter.
    expanded_groups: HashMap<Uuid, timeline::ExpandedState>,
    // Scope native actions to this reader, including in a split view
    // showing the same Room twice.
    room_token: Uuid,
    room_actions: Vec<usize>,
    room_speakers: Vec<(usize, u64)>,
    // Suppress a second invitation between the acknowledgement and the
    // next authoritative membership read.
    pub(crate) accepted_member: Option<koru_ai_core::bots::BotId>,
    cursor: usize,
    target_cursor: usize,
    pub open: Option<(koru_ai_core::bots::BotId, String, ChatId)>,
    /// **Another Bot, asked to open as itself** (Steven, 2026-11-23): a
    /// row naming the Bot this one talked to opens that Bot, not their
    /// private conversation — that is the Bot menu's *Private conversations*.
    pub open_bot: Option<(koru_ai_core::bots::BotId, String)>,
    pub pending: Option<wire::Command>,
    pub retry: Option<Instant>,
}
#[derive(Clone)]
enum Action {
    AddParticipant {
        bot: koru_ai_core::bots::BotId,
        rtl: bool,
    },
    RoomPause {
        rtl: bool,
    },
    Timeline(koru_ai_core::bots::BotId, String, ChatId),
    TimelineGroup,
    Thread(koru_ai_core::bots::BotId, String, ChatId),
    Document(DocumentId),
    /// **A file on this computer**, opened as a changed file's path is: a
    /// handoff's (2026-12-01).
    File(String),
    Review(koru_ai_core::bots::BotId, Uuid),
    Join,
}
struct Row {
    id: Uuid,
    heading: String,
    body: String,
    label: String,
    action: Option<Action>,
    before: Option<MessageId>,
    after: Option<MessageId>,
    top: f32,
    height: f32,
    targets: Vec<exchange::Target>,
    replies: Vec<reply::Reply>,
    routine: bool,
    /// Consecutive quiet timeline events (messages, routine runs, assigned
    /// threads) collapsed into one inline control.
    timeline_group: Option<std::rc::Rc<timeline::Group>>,
    /// A recipient's turn that could not start: the row offers *Retry*.
    stalled: Option<exchange::Stalled>,
    /// **A document a Bot made, drawn as its tile** (2026-12-01).
    tile: Option<tile::Tile>,
    /// **A handoff to another agent, drawn as its card** (2026-12-01).
    handoff: Option<handoff::Card>,
}
impl Row {
    fn rect(&self, area: Rect, scroll: f32) -> Rect {
        let top = area.y - scroll + self.top;
        match &self.tile {
            Some(tile) => tile::rect(tile, area, top, self.height),
            None => Rect::new(area.x, top, area.w, self.height),
        }
    }

    fn compact_height(
        &self,
        engine: &mut TextEngine,
        faces: &HashMap<Uuid, u8>,
        width: f32,
    ) -> f32 {
        // Measure the actual row inside a column. The question-card helper
        // only recognizes question-card names and returned zero for these rows.
        if let Some(group) = &self.timeline_group {
            return group
                .layout
                .get_or_init(|| {
                    timeline::GroupLayout::measure(
                        timeline::group_tree(group, engine, faces, width),
                        width,
                    )
                })
                .height();
        }
        let tree = koru_draw::el::col("Bot thread slot").child(self.compact_tree(
            engine,
            faces,
            width,
            &crate::CardLinkPaint::default(),
        ));
        questions::elements::layout(
            &tree,
            Rect::new(0.0, 0.0, width, f32::from(u16::MAX)),
            koru_draw::el::FrameCx::root(),
        )
        .rect_of("Bot message thread")
        .expect("thread row exists")
        .h
    }

    fn compact(&self) -> bool {
        self.tile.is_some()
            || self.handoff.is_some()
            || self.timeline_group.is_some()
            || matches!(
                self.action,
                Some(
                    Action::Timeline(..)
                        | Action::TimelineGroup
                        | Action::Thread(..)
                        | Action::Review(..)
                        | Action::RoomPause { .. }
                        | Action::AddParticipant { .. }
                ) | None
            )
    }
    fn focus_stops(&self) -> usize {
        if let Some(group) = &self.timeline_group {
            group.focus_stops()
        } else {
            self.targets.len()
        }
    }
    fn focus_key(&self, target_cursor: usize) -> koru_draw::el::Key {
        if let Some(group) = &self.timeline_group {
            group.focus_key(target_cursor)
        } else {
            self.targets
                .get(target_cursor)
                .map(exchange::target_key)
                .unwrap_or_else(|| koru_draw::el::Key::model(self.id.as_u128(), "bot-thread"))
        }
    }
    fn compact_tree(
        &self,
        engine: &mut TextEngine,
        faces: &HashMap<Uuid, u8>,
        width: f32,
        links: &crate::CardLinkPaint,
    ) -> koru_draw::el::El {
        if let Some(tile) = &self.tile {
            return tile::tree(self, tile);
        }
        if matches!(self.action, Some(Action::Timeline(..))) {
            return timeline::tree(self, engine, faces, width);
        }
        if let Some(card) = &self.handoff {
            return handoff::tree(self, card);
        }
        if matches!(self.action, Some(Action::Review(..))) {
            return reply_context::tree(self, engine, width);
        }
        if self.routine {
            return routine::tree(self, engine, faces, width, links);
        }
        if !self.targets.is_empty() {
            return exchange::tree(self, engine, faces, width, links);
        }
        use koru_draw::el::{Key, Role, row, text};
        use koru_draw::theme::{Ink, Space, roles};
        let words = if self.body.is_empty() {
            self.heading.clone()
        } else {
            format!("{} · {}", self.heading, self.body)
        };
        let mut tree = row("Bot message thread")
            .id(Key::model(self.id.as_u128(), "bot-thread"))
            .pad_x(Space::S2)
            .pad_y(Space::S1)
            .gap(Space::S2)
            .radius(koru_draw::theme::Radius::M)
            .items_center()
            .states(&THREAD_STATES);
        if let Some(Action::RoomPause { rtl } | Action::AddParticipant { rtl, .. }) = self.action {
            let heading = text(&self.heading)
                .role(roles::META)
                .ink(Ink::Secondary)
                .fill()
                .wrap();
            let label = text(&self.label)
                .role(roles::META)
                .ink(Ink::Accent)
                .fill()
                .wrap();
            tree = if rtl {
                tree.child(label).child(heading)
            } else {
                tree.child(heading).child(label)
            };
        } else if let Some(Action::Thread(bot, name, _)) = &self.action {
            tree = tree
                .child(
                    koru_draw::el::leaf(
                        "Bot identity",
                        chip::BotChip::new(
                            engine,
                            faces.get(&bot.as_uuid()).copied().unwrap_or(0),
                            name,
                        )
                        .with_hover_parent(Key::model(self.id.as_u128(), "bot-thread")),
                    )
                    .decorative(),
                )
                .child(
                    text(&self.body)
                        .role(roles::META)
                        .ink(Ink::Secondary)
                        .fill()
                        .wrap(),
                );
        } else {
            tree = tree.child(
                text(words.clone())
                    .role(roles::META)
                    .ink(Ink::Secondary)
                    .wrap(),
            );
        }
        if self.action.is_some() {
            tree.hit()
                .focusable()
                .action(koru_draw::el::Action::Click)
                .semantics(Role::Button)
                .name_text(
                    if matches!(
                        self.action,
                        Some(Action::RoomPause { .. } | Action::AddParticipant { .. })
                    ) {
                        format!("{words} · {}", self.label)
                    } else {
                        words
                    },
                )
        } else {
            tree
        }
    }
    fn labels(&self) -> Vec<(String, bool)> {
        self.action
            .as_ref()
            .map(|_| vec![(self.label.clone(), false)])
            .unwrap_or_default()
    }
}
impl State {
    pub(super) fn has_cards(&self) -> bool {
        // A cursor can belong to an unfinished scan. Only the completed
        // projection is visible, including while the next scan runs.
        !self.items.is_empty()
    }

    pub(crate) fn reference_stamp(&self) -> Option<timeline::Stamp> {
        self.references.stamp
    }

    pub fn new(page: Page) -> Self {
        let mut s = Self {
            opening: page.next.is_some(),
            room_token: Uuid::new_v4(),
            ..Self::default()
        };
        s.ingest(page);
        s
    }
    pub fn ingest(&mut self, page: Page) -> bool {
        if page.after != self.next {
            return false;
        }
        if page.after.is_none() {
            self.scan.clear();
            self.reference_scan = timeline::Batch {
                stamp: page.references.stamp,
                ..Default::default()
            };
        } else if page.references.stamp != self.reference_scan.stamp {
            // A change in the middle of a paginated scan requires one more
            // pass before this projection can claim the newer revision.
            self.reference_scan.stamp = None;
        }
        if page.references.unchanged {
            for card in &page.items {
                if let Some(item) = self.references.items.get(&card.id) {
                    self.reference_scan.items.insert(card.id, item.clone());
                }
            }
        } else {
            self.reference_scan.items.extend(page.references.items);
        }
        self.scan.extend(page.items);
        self.next = page.next;
        if self.next.is_some() {
            return false;
        }
        let changed = std::mem::take(&mut self.opening)
            || self.items != self.scan
            || self.references.items != self.reference_scan.items;
        self.references = std::mem::take(&mut self.reference_scan);
        if changed {
            self.items = std::mem::take(&mut self.scan);
        }
        changed
    }
    pub(crate) fn documents(&self) -> Vec<DocumentId> {
        self.items.iter().filter_map(|card| card.document).collect()
    }
}
impl ChatSurface {
    pub(crate) fn observer_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        mods: ModifiersState,
    ) -> bool {
        if let Focus::ManagedQuestion(id) = self.focus
            && let Some(handled) = self.managed_question_key(id, key, text, mods)
        {
            return handled;
        }
        if self.focus == Focus::ManagedAttention
            && let Some(handled) = self.managed_attention_key(key, text, mods)
        {
            return handled;
        }
        if self.focus == Focus::ManagedNavigation {
            return self.managed_navigation_key(key, mods).unwrap_or(false);
        }
        match key {
            Key::Named(NamedKey::Tab) => {
                self.step_managed_question(None, !mods.shift_key())
                    || self.focus_managed_attention(mods.shift_key())
                    || self.focus_managed_navigation(mods.shift_key())
                    || self.focus_last_work()
            }
            Key::Named(NamedKey::PageDown | NamedKey::PageUp) => {
                let delta = if matches!(key, Key::Named(NamedKey::PageDown)) {
                    -1.0
                } else {
                    1.0
                };
                self.scroll_by(MouseScrollDelta::PixelDelta(
                    winit::dpi::PhysicalPosition::new(
                        0.0,
                        (delta * self.conversation_hit_rect.h) as f64,
                    ),
                ))
            }
            _ => false,
        }
    }

    pub(crate) fn observer_mouse_down(&mut self, x: f32, y: f32) -> bool {
        if let Some(handled) = self.link_card_mouse_down(x, y) {
            return handled;
        }
        if self
            .jump_button()
            .is_some_and(|button| button.contains(x, y))
        {
            return self.jump_to_latest();
        }
        if let Some(scrollbar) = self
            .conversation_scrollbar()
            .filter(|bar| bar.in_gutter(x, y))
        {
            self.follow_tail = false;
            if scrollbar.on_thumb(x, y) {
                self.conversation_scroll_drag = Some(y - scrollbar.thumb_top);
            } else {
                let delta = if y < scrollbar.thumb_top {
                    -self.conversation_hit_rect.h
                } else {
                    self.conversation_hit_rect.h
                };
                self.conversation_scroll =
                    (self.conversation_scroll + delta).clamp(0.0, scrollbar.max_scroll);
            }
            return true;
        }
        if let Some(tile) = self.card_tile_at(x, y)
            && let Some(chat) = self.current_chat_id()
        {
            return self.open_tile(chat, &tile);
        }
        if let Some(handled) = self.managed_navigation_press(x, y) {
            return handled;
        }
        if let Some(handled) = self.managed_attention_press(x, y) {
            return handled;
        }
        if let Some(handled) = self.managed_question_press(x, y) {
            return handled;
        }
        if let Some(hit) = self.work_hit_at(x, y) {
            self.focus_work(hit);
            return self.toggle_work(hit);
        }
        if let Some(url) = self.user_link_at(x, y) {
            return self.click_link(&url, (x, y));
        }
        if let Some(url) = self.source_link_at(x, y) {
            open_web_link(&url);
            return true;
        }
        if let Some(hit) = self.response_text_hit(x, y) {
            self.focus = Focus::None;
            self.response_selection = Some(ResponseSelection {
                anchor: hit.position,
                focus: hit.position,
                dragging: true,
                pressed_link: hit.link,
            });
            return true;
        }
        self.response_selection = None;
        false
    }

    fn navigation(&self) -> &State {
        self.managed
            .as_ref()
            .map_or(&self.host_navigation, |state| &state.navigation)
    }
    pub(crate) fn navigation_mut(&mut self) -> &mut State {
        self.managed
            .as_mut()
            .map_or(&mut self.host_navigation, |state| &mut state.navigation)
    }
    pub fn observing_bot_thread(&self) -> bool {
        self.managed.as_ref().is_some_and(|state| {
            state.snapshot.origin.is_some()
                && state.snapshot.conversation.chat.branched_from.is_none()
        })
    }
    pub(crate) fn reset_managed_navigation_positions(&mut self) {
        {
            for row in &mut self.navigation_mut().rows {
                row.top = f32::NAN;
            }
        }
    }
    /// **Retry a Bot that could not start answering** another Bot's
    /// message: the engine's own *Retry* for that turn, in the two Bots'
    /// conversation.
    fn retry_stalled(&mut self, stalled: exchange::Stalled) -> bool {
        let thread = stalled.chat;
        self.queue_command(Command::Engine {
            thread,
            command: koru_ai_wire::bot_threads::Command::Retry {
                expected_generation: None,
                id: Uuid::new_v4(),
                thread,
                turn: stalled.turn,
                fresh: false,
            },
        })
    }
    /// The Bot a row asked to open as itself ([`State::open_bot`]).
    pub fn take_open_bot(&mut self) -> Option<(koru_ai_core::bots::BotId, String)> {
        self.navigation_mut().open_bot.take()
    }
    /// Host opens the selected engine conversation using its normal Bot tabs.
    pub fn take_open_bot_conversation(
        &mut self,
    ) -> Option<(koru_ai_core::bots::BotId, String, ChatId)> {
        self.navigation_mut().open.take()
    }
    pub(crate) fn rebuild_managed_navigation(&mut self, width: f32) {
        let observer = self.observing_bot_thread();
        let default_workspace = self.owned_destination().or(self.context_workspace);
        let Some(state) = &mut self.managed else {
            return;
        };
        state.navigation.origin_revision = room::origin_revision();
        let lang = self.lang;
        let focused = (self.focus == Focus::ManagedNavigation)
            .then(|| {
                state
                    .navigation
                    .rows
                    .get(state.navigation.cursor)
                    .map(|r| r.id)
            })
            .flatten();
        let mut rows = vec![];
        let first = self.message_layouts.first().and_then(|m| m.id);
        let mut push = |id, heading, body, label, action, before| {
            rows.push(Row {
                id,
                heading,
                body,
                label,
                action,
                before,
                after: None,
                top: f32::NAN,
                height: 0.0,
                targets: Vec::new(),
                replies: Vec::new(),
                routine: false,
                timeline_group: None,
                stalled: None,
                tile: None,
                handoff: None,
            })
        };
        if !state.snapshot.joined && !observer {
            push(
                state.thread().as_uuid(),
                t(lang, Words::BotsEngineReadAlong).into(),
                String::new(),
                t(lang, Words::BotsEngineJoin).into(),
                Some(Action::Join),
                first,
            );
        }
        if let Some(origin) = state.snapshot.origin.as_ref() {
            let title = if origin.title.is_empty() {
                t(
                    lang,
                    if origin.main {
                        Words::BotsMainConversation
                    } else {
                        Words::BotsOtherConversation
                    },
                )
            } else {
                &origin.title
            };
            let heading = if state.snapshot.conversation.chat.branched_from.is_some() {
                t(lang, Words::BotsEngineOrigin).into()
            } else {
                koru_i18n::fill(
                    t(lang, Words::BotsChildAskedBy),
                    &[&state.snapshot.conversation.label.bot_name],
                )
            };
            push(
                origin.thread.as_uuid(),
                heading,
                format!("{}: {}", t(lang, Words::BotsEngineOrigin), title),
                t(lang, Words::BotsChildOpenConversation).into(),
                Some(Action::Thread(
                    koru_ai_core::bots::BotId::from_uuid(origin.bot),
                    origin.name.clone(),
                    origin.thread,
                )),
                first,
            );
        }
        // Names are display data, never provider identities or copied prose.
        // A Room identifies every speaker, including the Bot owning this
        // tab. Older messages can predate another participant's deletion.
        let now = koru_ai_core::Timestamp::now().millis();
        let host = state
            .snapshot
            .conversation
            .label
            .bot_id
            .as_uuid()
            .to_string();
        for message in state.messages.values().filter(|m| {
            crate::managed::is_visible_message(m)
                && (m.workspace.is_some() || m.sender != host || state.snapshot.room.is_some())
        }) {
            if let Some(name) = room::origin_label(&state.snapshot, message, lang)
                .or_else(|| speaker(&state.snapshot, message, lang).map(|(name, _)| name))
            {
                push(
                    message.id,
                    name,
                    if state.snapshot.room.is_some() {
                        koru_i18n::time::relative_narrow(lang, message.created_at_ms, now)
                    } else {
                        String::new()
                    },
                    String::new(),
                    None,
                    Some(MessageId::from_uuid(message.id)),
                );
            }
        }
        // **Show each document once, at the time it was created** (2026-12-06):
        // pick the earliest output card per document so later edits refresh the
        // tile's preview revision (and stay in the Bot's Artifacts pane) without
        // re-surfacing duplicate cards at the bottom of the chat timeline.
        let mut revisions: HashMap<DocumentId, u64> = HashMap::new();
        let mut earliest_doc_card: HashMap<DocumentId, (u64, Uuid)> = HashMap::new();
        for card in &state.navigation.items {
            if !card.dispatches.is_empty() || card.routine.is_some() {
                continue;
            }
            if let Some(document) = card.document {
                let revision = revisions.entry(document).or_default();
                *revision = (*revision).max(card.sequence);
                let entry = earliest_doc_card
                    .entry(document)
                    .or_insert((card.sequence, card.id));
                if (card.sequence, card.id) < *entry {
                    *entry = (card.sequence, card.id);
                }
            }
        }
        // When older history has not been loaded yet (`state.before.is_some()`),
        // omit cards that predate the loaded message window so ancient thread
        // links and output tiles do not pile up out of place before the user
        // scrolls up — matching `exchange::rows`'s unloaded-origin guard.
        let oldest_loaded = state
            .before
            .and_then(|_| state.messages.keys().next().copied());
        // **Documents a Bot links in its reply show the same preview tile as
        // artifacts it created** (2026-12-06): if a reply links a Koru document
        // that does not already have an output card in this conversation, anchor
        // one preview tile to the earliest visible Bot message that linked it,
        // and let later mentions bump its preview revision without duplicating
        // the tile.
        let mut linked_docs_order: Vec<DocumentId> = Vec::new();
        let mut earliest_linked_doc: HashMap<DocumentId, (u64, Uuid, Option<String>)> =
            HashMap::new();
        for message in state.messages.values() {
            if message.sender.starts_with("person:") || !crate::managed::is_visible_message(message)
            {
                continue;
            }
            if oldest_loaded.is_some_and(|oldest| message.sequence < oldest) {
                continue;
            }
            for reference in crate::doc_links::assistant_documents(&message.content.body) {
                let revision = revisions.entry(reference.document).or_default();
                *revision = (*revision).max(message.sequence);
                if earliest_doc_card.contains_key(&reference.document) {
                    continue;
                }
                match earliest_linked_doc.get_mut(&reference.document) {
                    Some(existing) => {
                        if existing.2.is_none() && reference.label.is_some() {
                            existing.2 = reference.label;
                        }
                    }
                    None => {
                        linked_docs_order.push(reference.document);
                        earliest_linked_doc.insert(
                            reference.document,
                            (message.sequence, message.id, reference.label),
                        );
                    }
                }
            }
        }
        let visible_by_id: std::collections::HashSet<Uuid> = state
            .messages
            .values()
            .filter(|m| crate::managed::is_visible_message(m))
            .map(|m| m.id)
            .collect();
        let last_published_visible_seq = state
            .messages
            .values()
            .rev()
            .find(|m| crate::managed::is_visible_message(m))
            .map(|m| m.sequence);
        let next_visible_after = |sequence: u64| {
            state
                .messages
                .values()
                .find(|m| m.sequence > sequence && crate::managed::is_visible_message(m))
                .map(|m| MessageId::from_uuid(m.id))
        };
        let visible_at_or_before = |sequence: u64| {
            state
                .messages
                .values()
                .rev()
                .find(|m| m.sequence <= sequence && crate::managed::is_visible_message(m))
                .map(|m| MessageId::from_uuid(m.id))
        };
        let live_reply_id = self
            .message_layouts
            .iter()
            .rev()
            .find(|m| m.role == ChatRole::Assistant && m.state == MessageState::Pending)
            .and_then(|m| m.id);
        let mut tiles = Vec::new();
        if state.snapshot.room.is_some() {
            for note in state.messages.values().filter(|m| m.kind == "setup_note") {
                let Some(reference) = note
                    .content
                    .references
                    .first()
                    .filter(|r| r["notice"] == "session_setup_failed")
                else {
                    continue;
                };
                let Some((name, _)) = room::speaker(&state.snapshot, note, lang) else {
                    continue;
                };
                // An unresolved handoff already has actionable footer controls.
                if state.snapshot.turns.iter().any(|turn| {
                    turn.state == "needs_you" && reference["turn"] == turn.id.to_string()
                }) {
                    continue;
                }
                let reason = match reference["reason"].as_str() {
                    Some("provider") => Words::AiFailureProvider,
                    Some("run_ended" | "provider_exited") => Words::BotsEngineRunEnded,
                    Some("authentication_required") => Words::BotsEngineAuthRequired,
                    Some("memory_in_trash") => Words::BotsEngineMemoryInTrash,
                    Some("unsupported") => Words::BotsEngineAgentUnsupported,
                    Some("configuration") => Words::AiFailureConfiguration,
                    Some("model_unavailable") => Words::AiFailureModelUnavailable,
                    Some("reasoning_rejected") => Words::AiAgentReasoningRejected,
                    Some("rate_limited") => Words::BotsFailureRateLimited,
                    Some("quota_exceeded") => Words::BotsFailureQuotaExceeded,
                    Some("provider_overloaded") => Words::BotsFailureOverloaded,
                    Some("provider_timeout") => Words::RunFailureTimedOut,
                    Some("missing_executable") => Words::TerminalManagedInstallRequired,
                    Some("provider_version") => Words::TerminalManagedProviderIncompatible,
                    Some("provider_handshake") => Words::BotsRoutineFailureHandshake,
                    _ => Words::BotsEngineCouldNotStart,
                };
                let before = next_visible_after(note.sequence).or_else(|| {
                    live_reply_id.filter(|_| {
                        last_published_visible_seq.is_none_or(|last| note.sequence > last)
                    })
                });
                push(
                    note.id,
                    name,
                    t(lang, reason).to_owned(),
                    String::new(),
                    None,
                    before,
                );
            }
        }
        if !observer && state.navigation.pending.is_none() {
            let mut shown = std::collections::HashSet::new();
            for note in state
                .messages
                .values()
                .rev()
                .filter(|m| m.kind == "setup_note")
            {
                if let Some((bot, sender, name)) =
                    suggestion(&state.snapshot, note, &self.mention_names, lang)
                    && state.navigation.accepted_member != Some(bot)
                    && shown.insert(bot)
                {
                    push(
                        note.id,
                        t(lang, Words::RoomChatSuggest).replace("{name}", &sender),
                        String::new(),
                        t(lang, Words::RoomChatAdd).replace("{name}", name),
                        Some(Action::AddParticipant {
                            bot,
                            rtl: lang.is_rtl(),
                        }),
                        next_visible_after(note.sequence),
                    );
                }
            }
            if let Some(room) = &state.snapshot.room
                && let Some(target) = room.pause_target
            {
                push(
                    target,
                    t(lang, Words::RoomChatPause).replace(
                        "{count}",
                        &koru_i18n::time::LocaleFormat::for_system(Some(lang.tag()), None)
                            .whole_number_input(room.hop_count),
                    ),
                    String::new(),
                    t(lang, Words::AssignmentNeedsYou).into(),
                    Some(Action::RoomPause { rtl: lang.is_rtl() }),
                    None,
                );
            }
        }
        let mut timeline_entries: HashMap<Uuid, timeline::Entry> = HashMap::new();
        for card in &state.navigation.items {
            if state.snapshot.conversation.label.purpose == koru_ai_core::bots::BotChatPurpose::Main
                && card.dispatches.is_empty()
                && let (Some(bot), Some(thread)) = (card.bot, card.thread)
            {
                if !oldest_loaded.is_some_and(|oldest| card.sequence < oldest) {
                    let summary = state.navigation.references.items.get(&card.id);
                    let (heading, body) = timeline::describe(card, summary, lang);
                    if let Some(entry) = timeline::collapsible_entry(card, summary, lang, now) {
                        timeline_entries.insert(card.id, entry);
                    }
                    push(
                        card.id,
                        heading,
                        body,
                        t(lang, Words::BotsChildOpenConversation).into(),
                        Some(Action::Timeline(bot, card.bot_name.clone(), thread)),
                        next_visible_after(card.sequence),
                    );
                }
                continue;
            }
            if !card.dispatches.is_empty() || card.routine.is_some() {
                continue;
            }
            if oldest_loaded.is_some_and(|oldest| card.sequence < oldest) {
                continue;
            }
            if let (Some(bot), Some(thread)) = (card.bot, card.thread) {
                let before = next_visible_after(card.sequence);
                let body = koru_i18n::fill(
                    t(lang, Words::BotsEngineThreadSummary),
                    &[&card.messages.to_string(), &card.outputs.to_string()],
                );
                push(
                    card.id,
                    card.bot_name.clone(),
                    body,
                    t(lang, Words::BotsChildOpenConversation).into(),
                    Some(Action::Thread(bot, card.bot_name.clone(), thread)),
                    before,
                );
            } else if let Some(document) = card.document {
                if earliest_doc_card.get(&document) != Some(&(card.sequence, card.id)) {
                    continue;
                }
                let (before, after) = if visible_by_id.contains(&card.message) {
                    (None, Some(MessageId::from_uuid(card.message)))
                } else if let Some(next) = next_visible_after(card.sequence) {
                    (Some(next), None)
                } else if let Some(live) = live_reply_id
                    .filter(|_| last_published_visible_seq.is_none_or(|last| card.sequence > last))
                {
                    (None, Some(live))
                } else if let Some(prev) = visible_at_or_before(card.sequence) {
                    (None, Some(prev))
                } else {
                    (None, None)
                };
                let title = self
                    .document_titles
                    .get(&document)
                    .cloned()
                    .filter(|s| !s.is_empty())
                    .or_else(|| (!card.title.is_empty()).then(|| card.title.clone()))
                    .unwrap_or_else(|| t(lang, Words::AiDocumentLinkUntitled).into());
                tiles.push(Row {
                    id: card.id,
                    heading: t(lang, Words::ArtifactsTitle).into(),
                    body: title.clone(),
                    label: t(lang, Words::AiOpenStoredDocument).into(),
                    action: Some(Action::Document(document)),
                    before,
                    after,
                    top: f32::NAN,
                    height: 0.0,
                    targets: Vec::new(),
                    replies: Vec::new(),
                    routine: false,
                    timeline_group: None,
                    stalled: None,
                    handoff: None,
                    tile: Some(tile::Tile {
                        document,
                        workspace: card.workspace.or(default_workspace),
                        revision: revisions.get(&document).copied().unwrap_or(card.sequence),
                        kind: tile::kind_words(&card.kind, lang),
                        title,
                        col: 0,
                        two_up: false,
                        preview: None,
                    }),
                });
            }
        }
        let mut linked_sequences: HashMap<Uuid, u64> = HashMap::new();
        for document in linked_docs_order {
            let Some((sequence, message_id, fallback_label)) =
                earliest_linked_doc.remove(&document)
            else {
                continue;
            };
            let row_id = linked_doc_row_id(message_id, document);
            linked_sequences.insert(row_id, sequence);
            let title = self
                .document_titles
                .get(&document)
                .cloned()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| fallback_label.filter(|s| !s.trim().is_empty()))
                .unwrap_or_else(|| t(lang, Words::AiDocumentLinkUntitled).into());
            tiles.push(Row {
                id: row_id,
                heading: t(lang, Words::ArtifactsTitle).into(),
                body: title.clone(),
                label: t(lang, Words::AiOpenStoredDocument).into(),
                action: Some(Action::Document(document)),
                before: None,
                after: Some(MessageId::from_uuid(message_id)),
                top: f32::NAN,
                height: 0.0,
                targets: Vec::new(),
                replies: Vec::new(),
                routine: false,
                timeline_group: None,
                stalled: None,
                handoff: None,
                tile: Some(tile::Tile {
                    document,
                    workspace: default_workspace,
                    revision: revisions.get(&document).copied().unwrap_or(sequence),
                    kind: tile::kind_words("page", lang),
                    title,
                    col: 0,
                    two_up: false,
                    preview: None,
                }),
            });
        }
        drop(push);
        rows.extend(tiles);
        // **Each handoff to another agent, as its card** (2026-12-01), before
        // the reply that follows it — including a live pending reply so the
        // thinking indicator sits below the handoff card rather than above it.
        for message in state.messages.values().filter(|m| m.kind == "setup_note") {
            let Some(card) = message
                .content
                .references
                .first()
                .and_then(|reference| handoff::card(reference, lang))
            else {
                continue;
            };
            let before = next_visible_after(message.sequence).or_else(|| {
                live_reply_id.filter(|_| {
                    last_published_visible_seq.is_none_or(|last| message.sequence > last)
                })
            });
            rows.push(Row {
                id: message.id,
                heading: card.heading.clone(),
                body: format!("{} → {}", card.from, card.to),
                label: String::new(),
                action: card
                    .file
                    .as_ref()
                    .map(|file| Action::File(file.path.clone())),
                before,
                after: None,
                top: f32::NAN,
                height: 0.0,
                targets: Vec::new(),
                replies: Vec::new(),
                routine: false,
                timeline_group: None,
                stalled: None,
                tile: None,
                handoff: Some(card),
            });
        }
        rows.extend(reply_context::rows(state, lang));
        for card in state.navigation.items.iter().filter(|card| {
            card.routine.is_some()
                && state.snapshot.conversation.label.purpose
                    != koru_ai_core::bots::BotChatPurpose::Main
        }) {
            if oldest_loaded.is_some_and(|oldest| card.sequence < oldest) {
                continue;
            }
            let before = next_visible_after(card.sequence);
            if let Some(row) = routine::row(card, before, lang) {
                rows.push(row);
            }
        }
        // An observed exchange identifies the author of each actual message.
        // These are labels, not controls that send or join the conversation.
        let messages: HashMap<_, _> = state.messages.values().map(|m| (m.id, m)).collect();
        for row in rows
            .iter_mut()
            .filter(|row| row.action.is_none() && row.handoff.is_none())
        {
            if let Some(message) = messages.get(&row.id)
                && let Ok(sender) = message.sender.parse::<Uuid>()
                && let Some((name, avatar)) = speaker(&state.snapshot, message, lang)
            {
                let bot = koru_ai_core::bots::BotId::from_uuid(sender);
                row.targets.push(exchange::Target {
                    bot,
                    avatar,
                    rtl: lang.is_rtl(),
                    name: if message.workspace.is_some() {
                        row.heading.clone()
                    } else {
                        name.clone()
                    },
                    owner: bot,
                    owner_name: name,
                    chat: state.thread(),
                });
                // Keep the identity separate from the muted speaker metadata.
                if room::is_lead(&state.snapshot, sender) {
                    let lead = t(lang, Words::RoomPaneLead);
                    row.body = format!("{lead} · {}", row.body);
                }
            }
        }
        rows.extend(exchange::rows(
            &state.navigation.items,
            &self.message_layouts,
            lang,
        ));
        let positions: HashMap<_, _> = self
            .message_layouts
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.id.map(|id| (id, i)))
            .collect();
        let mut sequences: HashMap<_, _> = state
            .navigation
            .items
            .iter()
            .map(|c| (c.id, c.sequence))
            .collect();
        sequences.extend(linked_sequences);
        for card in &state.navigation.items {
            for dispatch in &card.dispatches {
                sequences
                    .entry(dispatch.group)
                    .and_modify(|sequence| *sequence = (*sequence).min(card.sequence))
                    .or_insert(card.sequence);
            }
        }
        rows.sort_by_key(|row| {
            (
                row.after
                    .or(row.before)
                    .and_then(|id| positions.get(&id).copied())
                    .unwrap_or(usize::MAX),
                u8::from(row.after.is_some()),
                match row.action {
                    Some(Action::Join) => 0,
                    Some(
                        Action::Thread(..)
                        | Action::AddParticipant { .. }
                        | Action::RoomPause { .. }
                        | Action::Timeline(..)
                        | Action::TimelineGroup
                        | Action::Document(..)
                        | Action::File(..)
                        | Action::Review(..),
                    ) => 1,
                    _ => 2,
                },
                // A failure and the next speaker share the same message anchor.
                // Preserve their order so the speaker stays beside the reply.
                sequences
                    .get(&row.id)
                    .copied()
                    .or_else(|| messages.get(&row.id).map(|m| m.sequence))
                    .unwrap_or(0),
            )
        });
        timeline::collapse_entries(
            &mut rows,
            &mut timeline_entries,
            &state.navigation.expanded_groups,
            lang,
        );
        // Tiles side by side where the chat is wide enough: each line's
        // second place goes to the next tile under the same message.
        let two_up = width >= tile::TWO_UP_MIN;
        let mut line: Option<((Option<MessageId>, Option<MessageId>), u8)> = None;
        for row in &mut rows {
            let anchor = (row.before, row.after);
            match &mut row.tile {
                Some(tile) => {
                    tile.two_up = two_up;
                    tile.col = match line {
                        Some((at, 0)) if two_up && at == anchor => 1,
                        _ => 0,
                    };
                    line = Some((anchor, tile.col));
                    // The preview the host already drew, else ask for it.
                    match self.document_previews.get(&tile.document) {
                        Some((revision, preview)) if *revision >= tile.revision => {
                            tile.preview = preview.clone();
                        }
                        stale => {
                            tile.preview = stale.and_then(|(_, preview)| preview.clone());
                            if self.previews_asked.get(&tile.document) < Some(&tile.revision) {
                                self.previews_asked.insert(tile.document, tile.revision);
                                self.preview_requests.push(crate::DocumentPreviewRequest {
                                    workspace: tile.workspace,
                                    document: tile.document,
                                    revision: tile.revision,
                                });
                            }
                        }
                    }
                }
                None => line = None,
            }
        }
        for row in &mut rows {
            reply::prepare(
                row,
                &mut self.engine,
                width,
                self.link_previews.then_some(&self.images),
            );
            if let Some(card) = &mut row.handoff {
                card.wrap = handoff::wraps(&mut self.engine, card, width);
            }
            row.height = if row.tile.is_some() {
                tile::height()
            } else if let Some(card) = &row.handoff {
                handoff::height(card)
            } else if row.compact() {
                row.compact_height(&mut self.engine, &self.bot_faces, width)
            } else {
                Actions {
                    id: row.id,
                    heading: &row.heading,
                    body: &row.body,
                    labels: &row.labels(),
                    focused: None,
                    disabled: false,
                }
                .height(&mut self.engine, width)
            };
        }
        let reply_icons: Vec<String> = if self.link_previews {
            rows.iter()
                .flat_map(|row| row.replies.iter())
                .flat_map(|reply| reply.blocks.iter())
                .flat_map(|block| {
                    block
                        .links
                        .iter()
                        .filter(|link| crate::has_preview_lead(&block.text, link))
                })
                .filter_map(|link| crate::link_preview::lookup(&link.url)?.icon)
                .collect()
        } else {
            Vec::new()
        };
        if let Some(id) = focused {
            if let Some(index) = rows.iter().position(|r| {
                r.action.is_some()
                    && (r.id == id
                        || r.timeline_group
                            .as_ref()
                            .is_some_and(|g| g.entries.iter().any(|entry| entry.card_id == id)))
            }) {
                state.navigation.cursor = index;
                let stops = rows[index].focus_stops();
                if stops > 0 {
                    state.navigation.target_cursor = state.navigation.target_cursor.min(stops - 1);
                } else {
                    state.navigation.target_cursor = 0;
                }
            } else {
                self.focus = Focus::Composer;
                self.composer.set_focused(true);
            }
        }
        state.navigation.room_speakers.clear();
        if state.snapshot.room.is_some() || messages.values().any(|m| m.workspace.is_some()) {
            state
                .navigation
                .room_speakers
                .extend(rows.iter().enumerate().filter_map(|(index, row)| {
                    if row.action.is_some()
                        || (row.targets.is_empty() && messages.get(&row.id)?.workspace.is_none())
                    {
                        return None;
                    }
                    Some((index, messages.get(&row.id)?.sequence))
                }));
        }
        state.navigation.room_actions = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                matches!(
                    r.action,
                    Some(Action::RoomPause { .. } | Action::AddParticipant { .. })
                )
            })
            .map(|(i, _)| i)
            .collect();
        state.navigation.rows = rows;
        state.navigation.cursor = state
            .navigation
            .cursor
            .min(state.navigation.rows.len().saturating_sub(1));
        for icon in reply_icons {
            self.ensure_link_icon(&icon);
        }
    }
    pub(crate) fn place_managed_navigation(
        &mut self,
        before: Option<MessageId>,
        mut top: f32,
    ) -> f32 {
        {
            let mut line: Option<f32> = None;
            for row in &mut self.navigation_mut().rows {
                if row.top.is_nan()
                    && row.after.is_none()
                    && (before.is_none() || row.before == before)
                {
                    // A line's second tile sits beside its first.
                    if let Some(tile) = &row.tile
                        && tile.two_up
                        && tile.col == 1
                        && let Some(line_top) = line.take()
                    {
                        row.top = line_top;
                        continue;
                    }
                    row.top = top;
                    line = row
                        .tile
                        .as_ref()
                        .filter(|tile| tile.two_up && tile.col == 0)
                        .map(|_| top);
                    top += row.height + CARD_GAP;
                }
            }
        }
        top
    }
    pub(crate) fn place_managed_navigation_after(
        &mut self,
        message: MessageId,
        mut top: f32,
    ) -> f32 {
        let mut line: Option<f32> = None;
        for row in &mut self.navigation_mut().rows {
            if row.top.is_nan() && row.after == Some(message) {
                // A line's second tile sits beside its first.
                if let Some(tile) = &row.tile
                    && tile.two_up
                    && tile.col == 1
                    && let Some(line_top) = line.take()
                {
                    row.top = line_top;
                    continue;
                }
                row.top = top;
                line = row
                    .tile
                    .as_ref()
                    .filter(|tile| tile.two_up && tile.col == 0)
                    .map(|_| top);
                top += row.height + CARD_GAP;
            }
        }
        top
    }
    pub(crate) fn navigation_turn_bounds(
        &self,
        message: MessageId,
    ) -> impl Iterator<Item = (f32, f32)> + '_ {
        self.navigation()
            .rows
            .iter()
            .filter(move |row| row.after.or(row.before) == Some(message))
            .map(|row| (row.top, row.top + row.height))
    }

    pub(crate) fn draw_managed_navigation_for(
        &mut self,
        canvas: &mut Scene,
        root: Affine,
        message: Option<MessageId>,
    ) {
        let area = self.conversation_rect();
        let nav = self
            .managed
            .as_ref()
            .map_or(&self.host_navigation, |state| &state.navigation);
        for (i, row) in nav.rows.iter().enumerate() {
            let belongs = match message {
                Some(id) => row.after.or(row.before) == Some(id),
                None => !row.after.or(row.before).is_some_and(|id| {
                    self.message_layouts
                        .iter()
                        .any(|message| message.id == Some(id))
                }),
            };
            if !belongs {
                continue;
            }
            let rect = row.rect(area, self.conversation_scroll);
            if rect.y + rect.h < area.y || rect.y > area.y + area.h {
                continue;
            }
            if row.compact() {
                let pointer =
                    (!self.review_covers(self.pointer.0, self.pointer.1)).then_some(self.pointer);
                if let Some(group) = &row.timeline_group {
                    let focused = (self.focus == Focus::ManagedNavigation && nav.cursor == i)
                        .then(|| group.focus_key(nav.target_cursor));
                    group.layout.get().expect("measured timeline group").paint(
                        canvas,
                        root,
                        &mut self.engine,
                        rect,
                        pointer,
                        focused,
                    );
                    continue;
                }
                let links = crate::CardLinkPaint {
                    pointer,
                    link_previews: self.link_previews,
                    icons: self.card_link_icons(
                        row.replies
                            .iter()
                            .flat_map(|reply| reply.blocks.iter())
                            .map(std::rc::Rc::as_ref),
                    ),
                };
                let tree = row.compact_tree(&mut self.engine, &self.bot_faces, rect.w, &links);
                let bounds =
                    questions::elements::layout(&tree, rect, koru_draw::el::FrameCx::root());
                let key = row.focus_key(nav.target_cursor);
                let frame = questions::elements::layout(
                    &tree,
                    rect,
                    koru_draw::el::FrameCx::root().with_interaction(koru_draw::el::Interaction {
                        hot: pointer.and_then(|(px, py)| bounds.hit_at(px, py)),
                        pressed: None,
                        focused: (self.focus == Focus::ManagedNavigation && nav.cursor == i)
                            .then_some(key),
                    }),
                );
                frame.paint(&tree, canvas, root, &mut self.engine);
                continue;
            }
            Actions {
                id: row.id,
                heading: &row.heading,
                body: &row.body,
                labels: &row.labels(),
                focused: (self.focus == Focus::ManagedNavigation && nav.cursor == i).then_some(0),
                disabled: nav.pending.is_some(),
            }
            .draw(canvas, root, &mut self.engine, rect, self.pointer);
        }
    }
    /// **The documents whose previews this chat wants**, taken once each
    /// (2026-12-01): the host draws each page and answers with
    /// [`Self::set_document_preview`]. A later save of a page asks again.
    pub fn take_document_preview_requests(&mut self) -> Vec<crate::DocumentPreviewRequest> {
        std::mem::take(&mut self.preview_requests)
    }

    /// **A document's preview, drawn by the host** — `None` for a page it
    /// could not read, which keeps its tile's grey lines. An answer older
    /// than one already held is ignored. Returns whether a tile changed.
    pub fn set_document_preview(
        &mut self,
        document: DocumentId,
        revision: u64,
        preview: Option<crate::DocumentPreview>,
    ) -> bool {
        if self
            .document_previews
            .get(&document)
            .is_some_and(|(held, _)| *held > revision)
        {
            return false;
        }
        self.document_previews
            .insert(document, (revision, preview.clone()));
        let mut changed = false;
        for state in self.managed.iter_mut() {
            for row in &mut state.navigation.rows {
                if let Some(tile) = &mut row.tile
                    && tile.document == document
                    && tile.revision <= revision
                {
                    tile.preview = preview.clone();
                    changed = true;
                }
            }
        }
        changed
    }

    pub(crate) fn managed_navigation_extent(&self) -> f32 {
        self.navigation()
            .rows
            .iter()
            .filter(|row| row.top.is_finite())
            .map(|row| row.top + row.height + CARD_GAP)
            .fold(0.0, f32::max)
    }
    pub(crate) fn managed_navigation_press(&mut self, x: f32, y: f32) -> Option<bool> {
        let area = self.conversation_hit_rect;
        if !area.contains(x, y) {
            return None;
        }
        let nav = self
            .managed
            .as_ref()
            .map_or(&self.host_navigation, |state| &state.navigation);
        for (i, row) in nav.rows.iter().enumerate() {
            let rect = row.rect(area, self.conversation_scroll);
            if !rect.contains(x, y) {
                continue;
            }
            if row.compact() {
                if let Some(group) = row.timeline_group.clone() {
                    let hit = group.layout.get()?.hit(rect, (x, y))?;
                    if hit == timeline::group_toggle_key(group.id) {
                        self.toggle_timeline_group(&group);
                        return Some(true);
                    }
                    for (filter, _) in group.filter_options() {
                        if hit == timeline::group_filter_key(group.id, filter) {
                            self.set_timeline_group_filter(&group, filter);
                            return Some(true);
                        }
                    }
                    if hit == timeline::group_more_key(group.id) {
                        self.show_more_timeline_group(&group);
                        return Some(true);
                    }
                    if let Some(entry) = group
                        .visible_entries()
                        .into_iter()
                        .find(|entry| timeline::entry_key(entry.card_id) == hit)
                    {
                        self.navigation_mut().open =
                            Some((entry.bot, entry.bot_name.clone(), entry.thread));
                        return Some(true);
                    }
                    return None;
                }
                if !row.targets.is_empty() || row.routine {
                    let tree = row.compact_tree(
                        &mut self.engine,
                        &self.bot_faces,
                        rect.w,
                        &crate::CardLinkPaint::default(),
                    );
                    let frame =
                        questions::elements::layout(&tree, rect, koru_draw::el::FrameCx::root());
                    if let Some(url) = reply::link_at(row, &frame, x, y) {
                        return Some(self.click_link(&url, (x, y)));
                    }
                    if let Some(stalled) = row.stalled.clone()
                        && frame.hit_at(x, y) == Some(exchange::retry_key(row.id))
                    {
                        return Some(self.retry_stalled(stalled));
                    }
                    if let Some(target) = reply::target_at(row, &frame, x, y).cloned() {
                        self.navigation_mut().open_bot = Some((target.owner, target.owner_name));
                        return Some(true);
                    }
                    if row.routine
                        && frame.hit_at(x, y)
                            == Some(koru_draw::el::Key::model(row.id.as_u128(), "bot-thread"))
                    {
                        return Some(self.activate_managed_navigation(i));
                    }
                    if let Some(target) = row
                        .targets
                        .iter()
                        .find(|target| frame.hit_at(x, y) == Some(exchange::target_key(target)))
                    {
                        let target = target.clone();
                        self.navigation_mut().open_bot = Some((target.owner, target.owner_name));
                        return Some(true);
                    }
                    return Some(false);
                }
                return Some(self.activate_managed_navigation(i));
            }
            let hit = Actions {
                id: row.id,
                heading: &row.heading,
                body: &row.body,
                labels: &row.labels(),
                focused: None,
                disabled: nav.pending.is_some(),
            }
            .hit(&mut self.engine, rect, x, y);
            return Some(hit.is_some() && self.activate_managed_navigation(i));
        }
        None
    }

    /// **The link in a timeline card's returned words under `(x, y)`** —
    /// Routine result and Bot exchange cards share the main chat's hover
    /// underline and OpenGraph link card.
    pub(crate) fn managed_navigation_conversation_link_at(
        &mut self,
        x: f32,
        y: f32,
    ) -> Option<crate::link_card::ConversationLink> {
        let area = self.conversation_hit_rect;
        if !area.contains(x, y) {
            return None;
        }
        let nav = self
            .managed
            .as_ref()
            .map_or(&self.host_navigation, |state| &state.navigation);
        let links = crate::CardLinkPaint::default();
        for row in &nav.rows {
            if !row.compact() || row.replies.is_empty() || (row.targets.is_empty() && !row.routine)
            {
                continue;
            }
            let rect = row.rect(area, self.conversation_scroll);
            if !rect.contains(x, y) {
                continue;
            }
            let tree = row.compact_tree(&mut self.engine, &self.bot_faces, rect.w, &links);
            let frame = questions::elements::layout(&tree, rect, koru_draw::el::FrameCx::root());
            if let Some(link) = reply::conversation_link_at(row, &frame, x, y) {
                return Some(link);
            }
        }
        None
    }
    pub(crate) fn focus_managed_navigation(&mut self, last: bool) -> bool {
        let nav = self
            .managed
            .as_mut()
            .map_or(&mut self.host_navigation, |state| &mut state.navigation);
        let positions = nav
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.action.is_some())
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let Some(index) = (if last {
            positions.last()
        } else {
            positions.first()
        }) else {
            return false;
        };
        nav.cursor = *index;
        nav.target_cursor = 0;
        self.focus = Focus::ManagedNavigation;
        self.composer.set_focused(false);
        self.conversation_scroll = nav.rows[*index].top.max(0.0);
        self.follow_tail = false;
        true
    }
    pub(crate) fn managed_navigation_key(
        &mut self,
        key: &Key,
        mods: ModifiersState,
    ) -> Option<bool> {
        let nav = self
            .managed
            .as_mut()
            .map_or(&mut self.host_navigation, |state| &mut state.navigation);
        if matches!(key, Key::Named(NamedKey::Tab)) && !koru_keys::is_chord(mods) {
            let targets = nav.rows.get(nav.cursor).map_or(0, Row::focus_stops);
            if !mods.shift_key() && nav.target_cursor + 1 < targets {
                nav.target_cursor += 1;
                return Some(true);
            }
            if mods.shift_key() && nav.target_cursor > 0 {
                nav.target_cursor -= 1;
                return Some(true);
            }
            let next = if mods.shift_key() {
                (0..nav.cursor)
                    .rev()
                    .find(|i| nav.rows[*i].action.is_some())
            } else {
                (nav.cursor + 1..nav.rows.len()).find(|i| nav.rows[*i].action.is_some())
            };
            if let Some(index) = next {
                nav.cursor = index;
                nav.target_cursor = if mods.shift_key() {
                    nav.rows[index].focus_stops().saturating_sub(1)
                } else {
                    0
                };
                self.conversation_scroll = nav.rows[index].top.max(0.0);
            } else if mods.shift_key()
                && (self.focus_managed_attention(true)
                    || self.step_managed_question(None, false)
                    || self.focus_last_work())
            {
            } else {
                self.focus = Focus::Composer;
                self.composer.set_focused(true);
            }
            return Some(true);
        }
        if matches!(key, Key::Named(NamedKey::Enter | NamedKey::Space)) && mods.is_empty() {
            let i = nav.cursor;
            return Some(self.activate_managed_navigation(i));
        }
        if matches!(key, Key::Named(NamedKey::Escape)) {
            self.focus = Focus::Composer;
            self.composer.set_focused(true);
            return Some(true);
        }
        None
    }
    fn activate_managed_navigation(&mut self, index: usize) -> bool {
        if let Some(group) = self
            .navigation()
            .rows
            .get(index)
            .and_then(|row| row.timeline_group.clone())
        {
            let cursor = self.navigation().target_cursor;
            if !group.expanded || cursor == 0 {
                self.toggle_timeline_group(&group);
                return true;
            }
            let filters = group.filter_options();
            if cursor <= filters.len() {
                self.set_timeline_group_filter(&group, filters[cursor - 1].0);
                return true;
            }
            let row_idx = cursor - 1 - filters.len();
            let visible = group.visible_entries();
            if let Some(entry) = visible.get(row_idx) {
                self.navigation_mut().open =
                    Some((entry.bot, entry.bot_name.clone(), entry.thread));
                return true;
            }
            if group.has_more() {
                self.show_more_timeline_group(&group);
                return true;
            }
            return false;
        }
        if let Some(target) = self
            .navigation()
            .rows
            .get(index)
            .and_then(|row| row.targets.get(self.navigation().target_cursor))
            .cloned()
        {
            self.navigation_mut().open_bot = Some((target.owner, target.owner_name));
            return true;
        }
        if let Some(Action::Thread(bot, name, chat) | Action::Timeline(bot, name, chat)) = self
            .navigation()
            .rows
            .get(index)
            .and_then(|row| row.action.clone())
        {
            self.navigation_mut().open = Some((bot, name, chat));
            return true;
        }
        let Some(state) = &mut self.managed else {
            return false;
        };
        if state.navigation.pending.is_some() {
            return false;
        }
        let Some(action) = state
            .navigation
            .rows
            .get(index)
            .and_then(|r| r.action.clone())
        else {
            return false;
        };
        let thread = state.thread();
        let command = match action {
            Action::RoomPause { .. } => {
                if state.snapshot.room.as_ref().and_then(|r| r.pause_target)
                    != Some(state.navigation.rows[index].id)
                {
                    return false;
                }
                self.show_assignment_attention(thread);
                return true;
            }
            Action::AddParticipant { bot, .. } => {
                let id = state.navigation.rows[index].id;
                if state.navigation.accepted_member == Some(bot)
                    || !state
                        .messages
                        .values()
                        .find(|m| m.id == id)
                        .and_then(|m| {
                            suggestion(&state.snapshot, m, &self.mention_names, self.lang)
                        })
                        .is_some_and(|(current, _, _)| current == bot)
                {
                    return false;
                }
                wire::Command::AddParticipant {
                    id: Uuid::new_v4(),
                    thread,
                    bot,
                }
            }
            Action::Review(bot, occurrence) => return self.open_routine_result(bot, occurrence),
            Action::TimelineGroup => return false,
            Action::Thread(bot, name, chat) | Action::Timeline(bot, name, chat) => {
                state.navigation.open = Some((bot, name, chat));
                return true;
            }
            Action::File(path) => return self.open_changed_file(&path),
            Action::Document(document) => {
                self.request_document_open(koru_link::KoruLink::Document {
                    document: document.as_uuid(),
                    node: None,
                });
                return true;
            }
            Action::Join => wire::Command::Join {
                id: Uuid::new_v4(),
                thread,
            },
        };
        if self.queue_command(Command::Engine {
            thread,
            command: command.clone(),
        }) {
            self.managed.as_mut().unwrap().navigation.pending = Some(command);
            self.messages_dirty = true;
        }
        true
    }

    fn toggle_timeline_group(&mut self, group: &timeline::Group) {
        let nav = self.navigation_mut();
        let was_expanded = group.expanded;
        for entry in &group.entries {
            nav.expanded_groups.remove(&entry.card_id);
        }
        if !was_expanded {
            nav.expanded_groups
                .insert(group.id, timeline::ExpandedState::initial());
        }
        nav.target_cursor = 0;
        self.refresh_managed_navigation_layout((!was_expanded).then_some(group.id));
    }

    fn set_timeline_group_filter(
        &mut self,
        group: &timeline::Group,
        filter: timeline::GroupFilter,
    ) {
        let nav = self.navigation_mut();
        for entry in &group.entries {
            nav.expanded_groups.remove(&entry.card_id);
        }
        nav.expanded_groups.insert(
            group.id,
            timeline::ExpandedState {
                visible_limit: timeline::INITIAL_VISIBLE,
                filter,
            },
        );
        self.refresh_managed_navigation_layout(Some(group.id));
    }

    fn show_more_timeline_group(&mut self, group: &timeline::Group) {
        let next_limit = group.visible_limit.saturating_add(timeline::PAGE_STEP);
        let filter = group.active_filter();
        let nav = self.navigation_mut();
        for entry in &group.entries {
            nav.expanded_groups.remove(&entry.card_id);
        }
        nav.expanded_groups.insert(
            group.id,
            timeline::ExpandedState {
                visible_limit: next_limit,
                filter,
            },
        );
        self.refresh_managed_navigation_layout(Some(group.id));
    }

    fn refresh_managed_navigation_layout(&mut self, reveal_group: Option<Uuid>) {
        let width = if self.message_width > 0.0 {
            self.message_width
        } else if self.conversation_hit_rect.w > 0.0 {
            self.conversation_hit_rect.w
        } else {
            self.conversation_rect().w
        };
        if width <= 0.0 {
            self.messages_dirty = true;
            return;
        }
        self.rebuild_managed_navigation(width);
        self.position_conversation_items();
        let viewport_h = if self.conversation_hit_rect.h > 0.0 {
            self.conversation_hit_rect.h
        } else {
            self.conversation_rect().h
        };
        let content_extent = self.conversation_content_extent();
        self.conversation_extent = self
            .pending_question_anchor
            .into_iter()
            .chain(self.question_navigation_anchor)
            .fold(content_extent, |extent, top| extent.max(top + viewport_h));
        if viewport_h > 0.0 {
            if let Some(group_id) = reveal_group
                && let Some((row_top, row_bottom)) = self
                    .navigation()
                    .rows
                    .iter()
                    .find(|row| {
                        row.top.is_finite()
                            && row
                                .timeline_group
                                .as_ref()
                                .is_some_and(|group| group.id == group_id)
                    })
                    .map(|row| (row.top, row.top + row.height + CARD_GAP))
                && row_bottom > self.conversation_scroll + viewport_h
            {
                let target = (row_bottom - viewport_h)
                    .min(row_top)
                    .max(self.conversation_scroll);
                self.conversation_scroll = target;
            }
            let max_scroll = (self.conversation_extent - viewport_h).max(0.0);
            self.conversation_scroll = self.conversation_scroll.clamp(0.0, max_scroll);
        }
    }

    pub(crate) fn managed_navigation_hover_changed(
        &mut self,
        old: (f32, f32),
        now: (f32, f32),
        covered: bool,
    ) -> bool {
        let area = self.conversation_hit_rect;
        let old_in = area.contains(old.0, old.1);
        let now_in = !covered && area.contains(now.0, now.1);
        if !old_in && !now_in {
            return false;
        }
        let hit_at = |point: (f32, f32)| {
            self.navigation().rows.iter().find_map(|row| {
                let layout = row.timeline_group.as_ref()?.layout.get()?;
                let rect = row.rect(area, self.conversation_scroll);
                if !rect.contains(point.0, point.1) {
                    return None;
                }
                layout.hit(rect, point)
            })
        };
        let before = if old_in { hit_at(old) } else { None };
        let after = if now_in { hit_at(now) } else { None };
        before != after
    }
}

fn linked_doc_row_id(message: Uuid, document: DocumentId) -> Uuid {
    // Deterministic per-(message, document) identity that stays stable across
    // rebuilds without colliding with the message id or document id itself.
    const SALT: u128 = 0x6c69_6e6b_6564_5f64_6f63_5f74_696c_6501;
    Uuid::from_u128(message.as_u128() ^ document.as_uuid().as_u128().rotate_left(17) ^ SALT)
}

#[cfg(test)]
mod tests;
