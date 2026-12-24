// SPDX-License-Identifier: MPL-2.0
//! Presentation state for a conversation whose engine owns its turns.
//! Input acceptance, live observations and published messages are separate
//! facts. This module opens no service or inference attempts. Its tools adapter
//! reuses ordinary chat rendering types without issuing ordinary chat commands.
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use koru_ai_core::{ChatId, ChatRole, Message, MessageId, MessageState, Timestamp};
use koru_ai_wire::{ChatTranscript, ProviderSettingsResponse, bot_threads as wire};
use uuid::Uuid;

pub(crate) const REFRESH_INTERVAL: Duration = Duration::from_millis(500);
/// Upper bound on idle refresh backoff once consecutive full refreshes return
/// no changes, keeping idle Bot tabs light on `koru-bots` and thread spawns.
pub(crate) const IDLE_REFRESH_MAX: Duration = Duration::from_secs(2);
/// Fast `Observe`-only poll cadence while a Bot turn is actively running so
/// streaming tokens arrive continuously on the same 80 ms cadence as ambient
/// working indicators instead of interleaving extra redraws between frames.
pub(crate) const STREAM_POLL_INTERVAL: Duration = Duration::from_millis(80);
/// Slow background refresh cadence while a working Bot tab sits behind another
/// tab so its spinner clears once its turn ends instead of animating forever.
pub(crate) const BACKGROUND_POLL_INTERVAL: Duration = Duration::from_secs(2);
const MAX_LIVE_BYTES: usize = 1024 * 1024;

pub(crate) struct Opened {
    pub navigation: crate::managed_navigation::Page,
    pub snapshot: wire::Snapshot,
    pub messages: Vec<wire::Message>,
    pub before: Option<u64>,
    pub after: u64,
    pub settings: Option<ProviderSettingsResponse>,
    pub questions: Vec<wire::Question>,
    pub attention: crate::managed_attention::Page,
}

#[cfg(test)]
pub(crate) mod tests;
pub(crate) struct Feed {
    pub summary_rev: u64,
    pub boot: Uuid,
    pub cursor: u64,
    pub gap: bool,
    pub entries: Vec<wire::Event>,
}
pub(crate) struct Refreshed {
    pub navigation: crate::managed_navigation::Page,
    pub snapshot: wire::Snapshot,
    pub messages: Vec<wire::Message>,
    pub after: u64,
    pub feed: Feed,
    pub questions: Vec<wire::Question>,
    pub attention: crate::managed_attention::Page,
}
pub(crate) struct Poll {
    pub reference_stamp: Option<crate::managed_navigation::timeline::Stamp>,
    pub navigation_after: Option<Uuid>,
    pub thread: ChatId,
    pub after: u64,
    pub boot: Option<Uuid>,
    pub cursor: u64,
    pub attention_after: Option<wire::OperationRef>,
    /// True when this poll should fetch the full snapshot/history/questions
    /// state; false for a lightweight `Observe`-only streaming tick while a
    /// Bot turn is running.
    pub full: bool,
}

pub(crate) struct Live {
    pub turn: wire::Turn,
    pub reply: MessageId,
    pub bot: Uuid,
    pub text: String,
    pub progress: crate::bot_presentation::Progress,
    /// False after a gap until a genuine turn-start observation establishes
    /// that subsequent deltas include the beginning of this reply.
    pub complete_prefix: bool,
    pub markdown: crate::live_markdown::LiveAnswer,
    pub pacer: crate::stream_pacer::StreamPacer,
}

pub(crate) struct State {
    pub navigation: crate::managed_navigation::State,
    /// Set by timeline layout. Routine runs, notices and cards can fill a
    /// Bot conversation without adding a single ordinary message.
    pub has_timeline_content: bool,
    pub snapshot: wire::Snapshot,
    pub room_changed: bool,
    pub attention: crate::managed_attention::State,
    pub questions: Vec<wire::Question>,
    pub requests_dirty: bool,
    pub messages: BTreeMap<u64, wire::Message>,
    /// Updated only as history arrives. The host reads it on its existing
    /// maintenance pass, so a visible chat never rescans its history.
    pub newest_reply_position: Option<u64>,
    /// Local rendering blocks, kept stable between deltas. These ids are not
    /// engine history identities and must never be used as durable links.
    blocks: BTreeMap<u64, Vec<koru_ai_core::MessageBlock>>,
    pub live: HashMap<Uuid, Live>,
    pub tools: crate::managed_tools::Observed,
    pub before: Option<u64>,
    pub history_pending: bool,
    pub history_anchor: Option<(MessageId, f32)>,
    pub after: u64,
    pub boot: Option<Uuid>,
    pub cursor: u64,
    pub gap: bool,
    pub poll_at: Instant,
    pub full_refresh_at: Instant,
    pub background_poll_at: Option<Instant>,
    pub polling: bool,
    /// Consecutive idle full refreshes that observed no change; backs off the
    /// idle poll cadence up to [`IDLE_REFRESH_MAX`] and resets to 0 on any
    /// activity or explicit refresh request.
    idle_unchanged: u8,
    pub history_changed: bool,
    pub pending_send: Option<wire::Command>,
    pub retry_send: bool,
    pub retry_at: Instant,
    /// Take-once diagnostic from an exact engine observation, not reply prose.
    pub notice: Option<String>,
    /// A reply being saved as a document. Kept after an uncertain answer so
    /// saving it again under the same name resends the same request and
    /// page, and finds the page instead of making a second one.
    pub save: Option<wire::Command>,
    /// **A switch to another agent on its way** (2026-12-01): sent again
    /// while the conversation works or its agent writes its note.
    pub handoff: Option<Handoff>,
    /// Most recent reported context window occupancy `(used, size)` for this
    /// managed Bot thread (from live `ContextUsage` events or the snapshot).
    pub context_usage: Option<(u64, u64)>,
}

/// A switch to another agent on its way ([`State::handoff`]).
#[derive(Clone)]
pub struct Handoff {
    /// The `Settings` command, with its handoff, sent again as it was.
    pub command: wire::Command,
    /// The old agent is writing its note.
    pub writing: bool,
    /// When to send it again; `None` while an answer is awaited.
    pub resend_at: Option<Instant>,
}

impl Handoff {
    /// The agents it moves between, as the chat names them.
    pub fn names(&self) -> (&str, &str) {
        match &self.command {
            wire::Command::Settings {
                handoff: Some(handoff),
                ..
            } => (&handoff.from, &handoff.to),
            _ => ("", ""),
        }
    }
    pub fn id(&self) -> Option<uuid::Uuid> {
        match &self.command {
            wire::Command::Settings { id, .. } => Some(*id),
            _ => None,
        }
    }
}

macro_rules! redacted {
    ($($ty:ty),+ $(,)?) => { $(impl std::fmt::Debug for $ty {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("ManagedConversation(<redacted>)")
        }
    })+ };
}
redacted!(Opened, Feed, Refreshed, Poll, State);

impl State {
    pub fn new(opened: &mut Opened, now: Instant) -> Self {
        let blocks = opened
            .messages
            .iter()
            .map(|m| (m.sequence, render_blocks(m, opened.snapshot.room.as_ref())))
            .collect();
        Self {
            notice: None,
            save: None,
            handoff: None,
            context_usage: opened
                .snapshot
                .context_usage
                .as_ref()
                .filter(|usage| usage.size > 0)
                .map(|usage| (usage.used, usage.size)),
            navigation: crate::managed_navigation::State::new(std::mem::take(
                &mut opened.navigation,
            )),
            snapshot: opened.snapshot.clone(),
            room_changed: opened.snapshot.room.is_some(),
            attention: crate::managed_attention::State::new(std::mem::take(&mut opened.attention)),
            has_timeline_content: false,
            questions: std::mem::take(&mut opened.questions),
            requests_dirty: true,
            newest_reply_position: opened
                .messages
                .iter()
                .filter(|m| m.published_reply && is_visible_message(m))
                .map(|m| m.sequence)
                .max(),
            messages: std::mem::take(&mut opened.messages)
                .into_iter()
                .map(|m| (m.sequence, m))
                .collect(),
            blocks,
            live: HashMap::new(),
            tools: Default::default(),
            before: opened.before,
            history_pending: false,
            history_anchor: None,
            after: opened.after,
            boot: None,
            cursor: 0,
            gap: false,
            poll_at: now,
            full_refresh_at: now,
            background_poll_at: None,
            polling: false,
            idle_unchanged: 0,
            history_changed: true,
            pending_send: None,
            retry_send: false,
            retry_at: now,
        }
    }
    pub fn thread(&self) -> ChatId {
        self.snapshot.conversation.chat.id
    }

    /// Current 1-based Pod queue position parsed from a live non-terminal
    /// queue notice (`"Queued (#n)..."`), if a turn is currently queued.
    pub fn queued_position(&self) -> Option<u32> {
        if !self.running() {
            return None;
        }
        self.notice
            .as_deref()?
            .strip_prefix("Queued (#")?
            .split(')')
            .next()?
            .parse::<u32>()
            .ok()
            .filter(|pos| *pos > 0)
    }
    pub fn poll(&mut self, now: Instant) -> Option<Poll> {
        self.background_poll_at = None;
        if self.polling || now < self.poll_at {
            return None;
        }
        self.polling = true;
        let full = !self.running() || now >= self.full_refresh_at;
        Some(Poll {
            reference_stamp: self.navigation.reference_stamp(),
            navigation_after: self.navigation.next,
            thread: self.thread(),
            after: self.after,
            boot: self.boot,
            cursor: self.cursor,
            attention_after: self.attention.next.clone(),
            full,
        })
    }
    /// Slow full-refresh poll for a working Bot tab behind another tab so a
    /// finished turn clears `running()` and stops the tab strip spinner.
    pub fn poll_background(&mut self, now: Instant) -> Option<Poll> {
        if !self.running() && self.pending_send.is_none() {
            self.background_poll_at = None;
            return None;
        }
        if self.polling {
            return None;
        }
        let Some(due) = self.background_poll_at else {
            self.background_poll_at = Some(now + BACKGROUND_POLL_INTERVAL);
            return None;
        };
        if now < due {
            return None;
        }
        self.polling = true;
        self.background_poll_at = Some(now + BACKGROUND_POLL_INTERVAL);
        Some(Poll {
            reference_stamp: self.navigation.reference_stamp(),
            navigation_after: self.navigation.next,
            thread: self.thread(),
            after: self.after,
            boot: self.boot,
            cursor: self.cursor,
            attention_after: self.attention.next.clone(),
            full: true,
        })
    }
    pub fn background_deadline(&self) -> Option<Instant> {
        if !self.running() && self.pending_send.is_none() {
            return None;
        }
        if self.polling {
            Some(Instant::now() + crate::reader::in_flight_poll_interval())
        } else {
            self.background_poll_at
        }
    }
    pub fn request_full_refresh(&mut self, now: Instant) {
        self.idle_unchanged = 0;
        self.poll_at = now;
        self.full_refresh_at = now;
    }
    pub fn settled(&mut self, now: Instant) {
        self.polling = false;
        if self.running() {
            self.idle_unchanged = 0;
            self.poll_at = now + STREAM_POLL_INTERVAL;
            if self.background_poll_at.is_some() {
                self.background_poll_at = Some(now + BACKGROUND_POLL_INTERVAL);
            }
        } else {
            if self.pending_send.is_some() {
                if self.background_poll_at.is_some() {
                    self.background_poll_at = Some(now + BACKGROUND_POLL_INTERVAL);
                }
            } else {
                self.background_poll_at = None;
            }
            let interval = match self.idle_unchanged {
                0..=1 => REFRESH_INTERVAL,
                2 => Duration::from_secs(1),
                _ => IDLE_REFRESH_MAX,
            };
            self.poll_at = now + interval;
            self.full_refresh_at = self.poll_at;
        }
    }
    pub fn observe_fast(&mut self, feed: Feed, now: Instant) -> bool {
        self.settled(now);
        let published = self.messages.values().map(|m| m.id).collect();
        let tools_changed = self
            .tools
            .apply(&feed, &self.snapshot, &self.snapshot, &published);
        self.observe_live(feed) || tools_changed
    }
    pub(crate) fn can_stop(&self) -> bool {
        if self.snapshot.room.is_some() {
            self.room_stop_target().is_some()
        } else {
            self.primary_turn().is_some()
        }
    }

    /// Room Stop fences the floor, even while a speaker is parked without
    /// an attached provider session. Pauses have their own card actions.
    pub(crate) fn room_stop_target(&self) -> Option<Uuid> {
        let room = self.snapshot.room.as_ref()?;
        let turns = &self.snapshot.turns;
        turns
            .iter()
            .find(|t| matches!(t.state.as_str(), "running" | "needs_you" | "parked"))
            .map(|t| t.id)
            .or_else(|| {
                room.queue_target.filter(|_| {
                    room.pause_target.is_none() && turns.iter().any(|t| t.state == "interrupted")
                })
            })
    }

    pub fn primary_turn(&self) -> Option<wire::Turn> {
        let bot = self.snapshot.conversation.label.bot_id.as_uuid();
        self.snapshot
            .turns
            .iter()
            .find(|t| {
                t.bot == bot && matches!(t.state.as_str(), "running" | "needs_you" | "interrupted")
            })
            .or_else(|| {
                self.snapshot
                    .turns
                    .iter()
                    .find(|t| matches!(t.state.as_str(), "running" | "needs_you" | "interrupted"))
            })
            .and_then(|t| {
                Some(wire::Turn {
                    id: t.id,
                    generation: t.generation,
                    worker: t.worker?,
                    session: t.session?,
                })
            })
    }
    pub fn running(&self) -> bool {
        self.snapshot.turns.iter().any(|t| t.state == "running")
    }

    pub fn refresh(&mut self, mut update: Refreshed, now: Instant) -> bool {
        if update.snapshot.conversation.chat.id != self.thread() {
            return false;
        }
        // A read already in flight may finish after a settings receipt.
        // It cannot roll the accepted model/mode revision back.
        if update.snapshot.settings_revision < self.snapshot.settings_revision {
            update.snapshot.settings_revision = self.snapshot.settings_revision;
            update.snapshot.conversation.chat.current_model =
                self.snapshot.conversation.chat.current_model.clone();
            update.snapshot.conversation.chat.agent_mode =
                self.snapshot.conversation.chat.agent_mode.clone();
            update.snapshot.conversation.chat.agent_fast =
                self.snapshot.conversation.chat.agent_fast;
        }
        self.history_changed = false;
        let published = self
            .messages
            .values()
            .chain(&update.messages)
            .map(|m| m.id)
            .collect();
        let tools_changed =
            self.tools
                .apply(&update.feed, &self.snapshot, &update.snapshot, &published);
        let old = &self.snapshot;
        let new = &update.snapshot;
        let snapshot_context_changed = old.context_usage != new.context_usage;
        self.room_changed |= old.room != new.room;
        let mut changed = tools_changed
            || old.room != new.room
            || old.conversation.chat != new.conversation.chat
            || old.joined != new.joined
            || old.participants != new.participants
            || old.origin != new.origin
            || snapshot_context_changed
            || old.waiting_messages != new.waiting_messages
            || old.paused != new.paused
            || old.team_paused != new.team_paused
            || old.turns.len() != new.turns.len()
            || old.turns.iter().zip(&new.turns).any(|(a, b)| {
                a.id != b.id
                    || a.state != b.state
                    || a.generation != b.generation
                    || a.worker != b.worker
                    || a.session != b.session
                    || a.reply_message != b.reply_message
                    || a.details != b.details
            });
        let model_changed = old.conversation.chat.current_model.provider
            != new.conversation.chat.current_model.provider
            || old.conversation.chat.current_model.requested_model
                != new.conversation.chat.current_model.requested_model;
        if model_changed {
            self.context_usage = None;
        } else if snapshot_context_changed
            && let Some(usage) = update
                .snapshot
                .context_usage
                .as_ref()
                .filter(|usage| usage.size > 0)
        {
            let next = Some((usage.used, usage.size));
            if self.context_usage != next {
                self.context_usage = next;
                changed = true;
            }
        }
        self.snapshot = update.snapshot;
        let previous_page = self.navigation.next;
        changed |= self.navigation.ingest(update.navigation);
        changed |= self.attention.ingest(update.attention);
        self.requests_dirty |= self.questions != update.questions;
        changed |= self.questions != update.questions;
        self.questions = update.questions;
        for message in update.messages {
            self.history_changed |= self.ingest(message);
        }
        changed |= self.history_changed;
        self.requests_dirty |= self.history_changed;
        self.after = self.after.max(update.after);
        let count = self.live.len();
        self.live.retain(|id, live| {
            self.snapshot.turns.iter().any(|t| {
                t.id == *id
                    && t.generation == live.turn.generation
                    && t.worker == Some(live.turn.worker)
                    && t.session == Some(live.turn.session)
            }) && !self.messages.values().any(|m| m.id == live.reply.as_uuid())
        });
        changed |= count != self.live.len();
        let had_live_entries = !update.feed.entries.is_empty() || update.feed.gap;
        if changed || had_live_entries || self.running() {
            self.idle_unchanged = 0;
        } else {
            self.idle_unchanged = self.idle_unchanged.saturating_add(1);
        }
        // Recompute next poll interval using the newly refreshed turn states
        // and idle streak so starting a running turn immediately switches to
        // the fast cadence and an idle unchanged thread backs off cleanly.
        self.full_refresh_at = now + REFRESH_INTERVAL;
        self.settled(now);
        if self.navigation.opening && self.navigation.next != previous_page {
            self.request_full_refresh(now);
        }
        changed |= self.observe_live(update.feed);
        changed
    }

    #[cfg(test)]
    fn observe(&mut self, feed: Feed) -> bool {
        let published = self.messages.values().map(|m| m.id).collect();
        let tools_changed = self
            .tools
            .apply(&feed, &self.snapshot, &self.snapshot, &published);
        self.observe_live(feed) || tools_changed
    }

    fn observe_live(&mut self, feed: Feed) -> bool {
        let reset = feed.gap || self.boot != Some(feed.boot);
        let mut changed = false;
        if reset {
            changed |= !self.live.is_empty();
            self.live.clear();
            self.cursor = 0;
        }
        self.boot = Some(feed.boot);
        let previous_count = self.live.len();
        for current in &self.snapshot.turns {
            let (Some(reply), Some(worker), Some(session)) =
                (current.reply_message, current.worker, current.session)
            else {
                continue;
            };
            if self.messages.values().any(|m| m.id == reply) {
                continue;
            }
            self.live.entry(current.id).or_insert_with(|| Live {
                turn: wire::Turn {
                    id: current.id,
                    generation: current.generation,
                    worker,
                    session,
                },
                reply: MessageId::from_uuid(reply),
                bot: current.bot,
                text: String::new(),
                progress: Default::default(),
                complete_prefix: false,
                markdown: Default::default(),
                pacer: Default::default(),
            });
        }
        changed |= previous_count != self.live.len();
        for event in feed.entries {
            if event.cursor <= self.cursor {
                continue;
            }
            self.cursor = event.cursor;
            let observation = event.observation;
            if observation.thread != self.thread().as_uuid() {
                continue;
            }
            if let wire::AgentEvent::ContextUsage { used, size } = observation.event {
                if size > 0 {
                    let next = Some((used, size));
                    if self.context_usage != next {
                        self.context_usage = next;
                        changed = true;
                    }
                }
                continue;
            }
            let turn = observation.turn;
            let Some(current) = self.snapshot.turns.iter().find(|t| {
                t.id == turn.id
                    && t.bot == observation.bot
                    && t.generation == turn.generation
                    && t.worker == Some(turn.worker)
                    && t.session == Some(turn.session)
            }) else {
                continue;
            };
            let Some(reply) = current.reply_message else {
                continue;
            };
            if let wire::AgentEvent::Notice { turn_id, text } = &observation.event {
                if turn_id.to_string() == turn.id.to_string() {
                    if !text.is_empty() {
                        self.notice = Some(text.chars().take(2048).collect());
                        changed = true;
                    } else if self
                        .notice
                        .as_deref()
                        .is_some_and(|n| n.starts_with("Queued (#"))
                    {
                        self.notice = None;
                        changed = true;
                    }
                }
                continue;
            }
            if self.messages.values().any(|m| m.id == reply) {
                continue;
            }
            let live = self.live.entry(turn.id).or_insert_with(|| Live {
                turn,
                reply: MessageId::from_uuid(reply),
                bot: observation.bot,
                text: String::new(),
                progress: Default::default(),
                complete_prefix: false,
                markdown: Default::default(),
                pacer: Default::default(),
            });
            match observation.event {
                wire::AgentEvent::TurnStarted { .. } => {
                    live.complete_prefix = true;
                }
                wire::AgentEvent::MessageDelta { text, .. } => {
                    if !text.is_empty() {
                        if self
                            .notice
                            .as_deref()
                            .is_some_and(|n| n.starts_with("Queued (#"))
                        {
                            self.notice = None;
                            changed = true;
                        }
                        changed |= live.progress != crate::bot_presentation::Progress::Typing;
                        live.progress = crate::bot_presentation::Progress::Typing;
                    }
                    if live.complete_prefix
                        && live.text.len().saturating_add(text.len()) <= MAX_LIVE_BYTES
                    {
                        live.text.push_str(&text);
                        changed |= !text.is_empty();
                    } else {
                        changed |= !live.text.is_empty();
                        live.text.clear();
                        live.complete_prefix = false;
                    }
                }
                wire::AgentEvent::ToolStarted { .. }
                | wire::AgentEvent::ToolCompleted { .. }
                | wire::AgentEvent::WaitingForInput { .. }
                | wire::AgentEvent::TurnCompleted { .. }
                | wire::AgentEvent::TurnCancelled { .. }
                | wire::AgentEvent::TurnFailed { .. } => {
                    changed |= live.progress != crate::bot_presentation::Progress::Thinking;
                    live.progress = crate::bot_presentation::Progress::Thinking;
                }
                _ => {}
            }
        }
        self.cursor = self.cursor.max(feed.cursor);
        let gap = self.live.values().any(|live| !live.complete_prefix);
        changed |= self.gap != gap;
        self.gap = gap;
        changed
    }

    /// Display label recorded in `content.references` when this message was
    /// sent to the Bot by an outside MCP client rather than the user directly
    /// in Koru.
    pub(crate) fn external_sender(&self, id: MessageId) -> Option<&str> {
        let target = id.as_uuid();
        self.messages.values().find_map(|message| {
            if message.id != target {
                return None;
            }
            message.content.references.iter().find_map(|reference| {
                (reference.get("kind").and_then(serde_json::Value::as_str)
                    == Some("external_sender"))
                .then(|| {
                    reference
                        .get("label")
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .flatten()
            })
        })
    }

    /// This is a rendering projection. No ordinary AI repository is written,
    /// and provider/model facts absent from the engine history stay absent.
    pub fn transcript(&self) -> ChatTranscript {
        let messages = self
            .messages
            .values()
            .filter(|m| is_visible_message(m))
            .enumerate()
            .map(|(index, m)| Message {
                id: MessageId::from_uuid(m.id),
                chat_id: self.thread(),
                ordinal: index as u32,
                role: if m.sender.starts_with("person:") {
                    ChatRole::User
                } else {
                    ChatRole::Assistant
                },
                state: MessageState::Complete,
                markdown: m.content.body.clone(),
                origin_message_id: None,
                provider: None,
                requested_model: None,
                resolved_model: None,
                error_class: None,
                created_at: Timestamp::from_millis(m.created_at_ms),
                completed_at: Some(Timestamp::from_millis(m.created_at_ms)),
            })
            .collect();
        ChatTranscript {
            active_attempt: None,
            chat: self.snapshot.conversation.chat.clone(),
            tool_policy: koru_ai_core::ChatToolPolicy {
                chat_id: self.thread(),
                mode: koru_ai_core::ToolMode::Manual,
                workspace_ids: vec![],
            },
            messages,
            tool_activities: self.tools.rows(),
            notices: vec![],
            blocks: self.blocks.values().flatten().cloned().collect(),
            pinned_documents: vec![],
            feedback: vec![],
            usage: vec![],
            sources: vec![],
            reasoning_control: None,
            agent_commands: None,
            attachments: self
                .messages
                .values()
                .flat_map(|message| {
                    message.content.attachments.iter().filter_map(move |value| {
                        serde_json::from_value::<koru_ai_core::ChatAttachment>(value.clone())
                            .ok()
                            .filter(|attachment| {
                                attachment.message_id.map(|id| id.as_uuid()) == Some(message.id)
                            })
                    })
                })
                .collect(),
        }
    }

    pub fn ingest(&mut self, message: wire::Message) -> bool {
        if self.messages.get(&message.sequence).is_some_and(|old| {
            old.id == message.id
                && old.sender_info == message.sender_info
                && old.workspace == message.workspace
                && old.published_reply == message.published_reply
                && old.content.body == message.content.body
                && old.content.references == message.content.references
        }) {
            return false;
        }
        self.blocks.insert(
            message.sequence,
            render_blocks(&message, self.snapshot.room.as_ref()),
        );
        if message.published_reply && is_visible_message(&message) {
            self.newest_reply_position = self.newest_reply_position.max(Some(message.sequence));
        }
        self.messages.insert(message.sequence, message);
        self.requests_dirty = true;
        true
    }
}

/// Whether `message` is rendered in [`State::transcript`] (and therefore present
/// in `ChatSurface::message_layouts`).
///
/// Both transcript projection and navigation-card anchoring share this single
/// predicate so a card or handoff can never anchor `before` a hidden message
/// (such as an empty approval answer, a `turn_stopped` marker, or an `engine`
/// message) and fall through to the tail of the conversation.
pub(crate) fn is_visible_message(m: &wire::Message) -> bool {
    m.kind == "words"
        && m.sender != "engine"
        && !(m.content.body.is_empty()
            && m.content.references.iter().any(|r| {
                r.get("answer").is_some()
                    || (!m.sender.starts_with("person:")
                        && r.get("notice").and_then(|v| v.as_str()) == Some("turn_stopped"))
            }))
}

fn render_blocks(
    message: &wire::Message,
    room: Option<&koru_ai_core::bots::references::RoomInfo>,
) -> Vec<koru_ai_core::MessageBlock> {
    if message.kind != "words"
        || message.sender == "engine"
        || message.sender.starts_with("person:")
    {
        return vec![];
    }
    let body = &message.content.body;
    let projected = room.and_then(|room| handoff_mention(message, room));
    koru_ai_core::finalize_markdown(
        MessageId::from_uuid(message.id),
        projected.as_deref().unwrap_or(body),
    )
}

/// The carrier saves a readable address and the recipient's stable id
/// separately. Rejoin those for display, including messages already saved.
fn handoff_mention(
    message: &wire::Message,
    room: &koru_ai_core::bots::references::RoomInfo,
) -> Option<String> {
    let body = message.content.body.strip_prefix('@')?;
    let handoff = message.content.references.first()?;
    if handoff.get("kind")?.as_str()? != "room_handoff" {
        return None;
    }
    let to = Uuid::parse_str(handoff.get("to")?.as_str()?).ok()?;
    let member = room.participants.iter().find(|p| p.bot_id == to)?;
    let name = member.name.trim();
    if name.is_empty() {
        return None;
    }
    // Display names can contain commas. The carrier's address has the same
    // number, even when the person typed the name with different casing.
    let end = body.match_indices(", ").nth(name.matches(", ").count())?.0;
    if body[..end].to_lowercase() != name.to_lowercase() {
        return None;
    }
    let request = &body[end + 2..];
    let mut label = String::new();
    for ch in name.chars() {
        if ch.is_ascii_punctuation() {
            label.push('\\');
        }
        label.push(ch);
    }
    let lead = crate::doc_links::BOT_CHIP_LEAD;
    let url = koru_link::bot_link(to, name);
    Some(format!("[{lead}{label}]({url}), {request}"))
}
